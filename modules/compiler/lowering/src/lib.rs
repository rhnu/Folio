//! Pure target legalization from typed HIR to source-mapped MIR.

use std::collections::{BTreeSet, HashMap};

use folio_diagnostics::{Diagnostic, Severity};
use folio_hir::{ExpressionFact, ExpressionKind, MemberFact, MemberKind, Statement, Symbol, Type};
use folio_mir::{
    BinaryOp, Decision, ExternalSlot, Function, Local, Op, Property, Script, SlotId,
    Type as MirType, UnaryOp, Value, Variable,
};
use folio_profiles::{Feature, FlagScope, TargetAbi, TargetProfile, Unsupported, UserFlag};
use folio_source::SourceSpan;

fn reject(code: &str, message: impl Into<String>, source: SourceSpan) -> Diagnostic {
    Diagnostic::new(code, Severity::Error, message).at(source)
}

fn select(abi: TargetAbi, feature: Feature, source: SourceSpan) -> Result<Decision, Diagnostic> {
    match abi.select(feature) {
        Ok(selection) => Ok(Decision { selection, source }),
        Err(Unsupported::FloatRemainder) => Err(reject(
            "target.float-remainder",
            "Skyrim supports remainder only for two Int operands",
            source,
        )),
    }
}

fn target_type(ty: &Type) -> Option<MirType> {
    Some(match ty {
        Type::Void | Type::None => MirType::None,
        Type::Int => MirType::Int,
        Type::Float => MirType::Float,
        Type::Bool => MirType::Bool,
        Type::String => MirType::String,
        Type::Script(name) => MirType::Object(name.clone()),
        Type::Array(item)
            if !matches!(
                **item,
                Type::Void | Type::None | Type::Array(_) | Type::Error
            ) =>
        {
            MirType::Array(Box::new(target_type(item)?))
        },
        _ => return None,
    })
}

/// Papyrus widens signed integers with the VM's single-precision rounding.
#[expect(
    clippy::cast_precision_loss,
    reason = "Papyrus Int-to-Float conversion uses VM single-precision rounding"
)]
fn papyrus_float(value: i32) -> f32 { value as f32 }

fn literal(text: &str, ty: &Type) -> Option<Value> {
    let normalized = folio_hir::normalize_constant_literal_text(text)?;
    let text = normalized.as_str();
    match ty {
        Type::Bool if text.eq_ignore_ascii_case("true") => Some(Value::Bool(true)),
        Type::Bool if text.eq_ignore_ascii_case("false") => Some(Value::Bool(false)),
        Type::Int => folio_hir::decode_integer_literal(text).map(Value::Int),
        Type::Float => text
            .parse::<f32>()
            .ok()
            .or_else(|| folio_hir::decode_integer_literal(text).map(papyrus_float))
            .filter(|n| n.is_finite())
            .map(Value::Float),
        Type::String if text.starts_with('"') && text.ends_with('"') && text.len() >= 2 => {
            folio_hir::decode_string_literal(text).map(Value::String)
        },
        Type::None | Type::Array(_) | Type::Script(_) if text.eq_ignore_ascii_case("none") => {
            Some(Value::None)
        },
        _ => None,
    }
}

fn default_value(ty: &Type) -> Value {
    match ty {
        Type::Int => Value::Int(0),
        Type::Float => Value::Float(0.0),
        Type::Bool => Value::Bool(false),
        Type::String => Value::String(String::new()),
        _ => Value::None,
    }
}

fn member_name(symbol: &Symbol) -> Option<&str> {
    match symbol {
        Symbol::Member { name, .. }
        | Symbol::StateMember { name, .. }
        | Symbol::PropertyAccessor { name, .. } => Some(name),
        _ => None,
    }
}

/// A cancellation never publishes a partial result or becomes a script diagnostic.
#[derive(Debug)]
pub enum LoweringError {
    Cancelled,
    Rejected(Vec<Diagnostic>),
}

/// Legalize one source script using the project's stable custom flag bit allocation.
///
/// # Errors
/// Returns diagnostics for invalid declarations, unsupported target features, or invalid MIR.
pub fn lower_script(
    source: &folio_hir::Script,
    target: TargetProfile,
    user_flags: &[UserFlag],
) -> Result<Script, Vec<Diagnostic>> {
    match try_lower_script(source, target, user_flags, &|| false) {
        Ok(script) => Ok(script),
        Err(LoweringError::Rejected(issues)) => Err(issues),
        Err(LoweringError::Cancelled) => unreachable!("unconditional lowering cannot be cancelled"),
    }
}

/// Lower a script with cooperative cancellation at declaration and statement boundaries.
///
/// # Errors
/// Returns cancellation or the complete diagnostics for a rejected script.
#[tracing::instrument(skip_all, fields(
    script = source.name.as_ref().map_or("<missing>", |name| name.text.as_str()),
    target = target.id()
))]
pub fn try_lower_script(
    source: &folio_hir::Script,
    target: TargetProfile,
    user_flags: &[UserFlag],
    cancelled: &dyn Fn() -> bool,
) -> Result<Script, LoweringError> {
    if cancelled() {
        return Err(LoweringError::Cancelled);
    }
    let mut errors = Vec::new();
    if !target.accepts(source.dialect) {
        errors.push(Diagnostic::new(
            "target.unimplemented",
            Severity::Error,
            format!("no backend for {}", target.id()),
        ));
        return Err(LoweringError::Rejected(errors));
    }
    let definitions = target
        .abi
        .flag_dialect()
        .standard_flags()
        .iter()
        .map(|flag| UserFlag {
            name: flag.name.into(),
            bit: Some(flag.bit),
            scopes: flag.scopes.to_vec(),
        })
        .chain(user_flags.iter().cloned())
        .collect::<Vec<_>>();
    let user_flags = definitions.as_slice();
    let mut script = script_header(source, target, user_flags, &mut errors)?;
    if source.states.iter().filter(|state| state.auto).count() > 1 {
        errors.push(reject(
            "target.multiple-auto-states",
            "only one auto state is permitted",
            script.source,
        ));
    }
    validate_function_shapes(source, &mut errors);
    lower_members(source, user_flags, &mut script, &mut errors, cancelled)?;
    lower_bodies(
        source,
        target,
        user_flags,
        &mut script,
        &mut errors,
        cancelled,
    )?;
    if cancelled() {
        return Err(LoweringError::Cancelled);
    }
    if let Err(issues) = folio_mir::validate(&script) {
        errors.extend(issues.iter().map(mir_diagnostic));
    }
    if cancelled() {
        return Err(LoweringError::Cancelled);
    }
    if errors.is_empty() {
        tracing::debug!(
            functions = script.functions.len(),
            variables = script.variables.len(),
            decisions = script.decisions.len(),
            "target legalization complete"
        );
        Ok(script)
    } else {
        tracing::warn!(errors = errors.len(), "target legalization rejected script");
        Err(LoweringError::Rejected(errors))
    }
}

fn script_header(
    source: &folio_hir::Script,
    target: TargetProfile,
    user_flags: &[UserFlag],
    errors: &mut Vec<Diagnostic>,
) -> Result<Script, LoweringError> {
    let Some(name) = &source.name else {
        return Err(LoweringError::Rejected(vec![Diagnostic::new(
            "lowering.missing-script",
            Severity::Error,
            "script declaration is missing",
        )]));
    };
    let Some(flag_table) = user_flags
        .iter()
        .map(|flag| Some((flag.name.clone(), flag.bit?)))
        .collect::<Option<Vec<_>>>()
    else {
        return Err(LoweringError::Rejected(vec![reject(
            "target.flag-allocation",
            "user flag lacks an allocated bit",
            name.span,
        )]));
    };
    let methods = select(target.abi, Feature::StateMethods, name.span)
        .map_err(|issue| LoweringError::Rejected(vec![issue]))?;
    Ok(Script {
        target,
        flag_table,
        name: name.text.clone(),
        parent: source
            .parent
            .as_ref()
            .map_or_default(|name| name.text.clone()),
        flags: flag_bits(
            &source.flags,
            user_flags,
            FlagScope::Script,
            name.span,
            errors,
        ),
        auto_state: source
            .states
            .iter()
            .find(|state| state.auto)
            .map_or_default(|state| state.name.clone()),
        variables: Vec::new(),
        external_slots: external_slots(source, errors),
        properties: Vec::new(),
        functions: Vec::from(folio_mir::state_methods(target.abi, name.span)),
        state_names: source
            .states
            .iter()
            .map(|state| state.name.clone())
            .collect(),
        source: name.span,
        decisions: vec![methods],
    })
}

/// Report target representation limits separately from malformed compiler output.
fn mir_diagnostic(error: &folio_mir::ValidationError) -> Diagnostic {
    use folio_mir::{Capacity, ValidationErrorKind};
    let code = match &error.kind {
        ValidationErrorKind::Capacity { resource, .. } => match resource {
            Capacity::States => "target.state-capacity",
            Capacity::Variables => "target.variable-capacity",
            Capacity::Properties => "target.property-capacity",
            Capacity::GlobalFunctions
            | Capacity::EmptyStateMembers
            | Capacity::NamedStateMembers(_) => "target.function-capacity",
            Capacity::FrameSlots => "target.frame-capacity",
            Capacity::CallArguments => "target.argument-capacity",
        },
        _ => "lowering.invalid-mir",
    };
    reject(code, error.kind.to_string(), error.source)
}

/// Project inherited variable identities without emitting parent storage.
fn external_slots(source: &folio_hir::Script, errors: &mut Vec<Diagnostic>) -> Vec<ExternalSlot> {
    source
        .external_members
        .iter()
        .filter(|member| matches!(member.kind, MemberKind::Variable))
        .filter_map(|member| {
            if let Symbol::Member { script, name, .. } = &member.symbol
                && let Some(ty) = target_type(&member.ty)
            {
                Some(ExternalSlot {
                    owner: script.clone(),
                    name: name.clone(),
                    ty,
                })
            } else {
                errors.push(reject(
                    "target.invalid-type",
                    "invalid inherited storage",
                    member.span,
                ));
                None
            }
        })
        .collect()
}

mod script;
use script::{lower_bodies, lower_members};

fn validate_function_shapes(source: &folio_hir::Script, errors: &mut Vec<Diagnostic>) {
    // An instance name has one signature across all states and its ancestor chain.
    let mut functions = HashMap::new();
    for member in source.external_members.iter().chain(&source.members) {
        if matches!(member.kind, MemberKind::Function { global: false, .. })
            && !matches!(member.symbol, Symbol::PropertyAccessor { .. })
            && let Some(name) = member_name(&member.symbol)
        {
            functions.entry(name.to_lowercase()).or_insert(member);
        }
    }
    for member in &source.members {
        let MemberKind::Function { event, global, .. } = member.kind else {
            continue;
        };
        let Some(name) = member_name(&member.symbol) else {
            continue;
        };
        if matches!(member.symbol, Symbol::PropertyAccessor { .. }) {
            continue;
        }
        if (name.eq_ignore_ascii_case("OnBeginState") || name.eq_ignore_ascii_case("OnEndState"))
            && (!event || global || member.ty != Type::Void || !member.parameters.is_empty())
        {
            errors.push(reject(
                "target.state-event-signature",
                "state lifecycle event must be a void event with no parameters",
                member.span,
            ));
        }
        if !global
            && let Some(other) = functions.get(&name.to_lowercase())
            && member.symbol != other.symbol
            && (event != matches!(other.kind, MemberKind::Function { event: true, .. })
                || !member.ty.same_type(&other.ty)
                || member.parameters.len() != other.parameters.len()
                || member
                    .parameters
                    .iter()
                    .zip(&other.parameters)
                    .any(|(left, right)| !left.ty.same_type(&right.ty)))
        {
            errors.push(reject(
                "target.override-signature",
                format!("{name} does not match another state or inherited signature"),
                member.span,
            ));
        }
    }
}

fn flag_bits(
    flags: &[String],
    user_flags: &[UserFlag],
    scope: FlagScope,
    span: SourceSpan,
    errors: &mut Vec<Diagnostic>,
) -> u32 {
    let mut bits = 0u32;
    for flag in flags {
        if matches!(
            flag.to_ascii_lowercase().as_str(),
            "auto" | "autoreadonly" | "global" | "native"
        ) {
            continue;
        }
        let Some(definition) = user_flags
            .iter()
            .find(|definition| definition.name.eq_ignore_ascii_case(flag))
        else {
            errors.push(reject(
                "target.unknown-flag",
                format!("unknown user flag {flag}"),
                span,
            ));
            continue;
        };
        if definition.applies_to(scope) {
            if let Some(bit) = definition
                .bit
                .and_then(|bit| 1u32.checked_shl(u32::from(bit)))
            {
                bits |= bit;
            } else {
                errors.push(reject(
                    "target.flag-bit",
                    "user flag bit exceeds PEX limit",
                    span,
                ));
            }
        }
    }
    bits
}

mod function;
use function::FunctionLowerer;

#[cfg(test)]
mod tests;
