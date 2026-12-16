//! Object layout, state method ABI, and target table capacities.
use folio_profiles::FlagScope;

use super::{
    BTreeMap, BTreeSet, Capacity, Function, Layout, Script, SlotId, SourceSpan, Type,
    ValidationError, ValidationErrorKind as Kind, check_capacity, error, expect_type, literal_type,
    unique,
};
use crate::FunctionOrigin;

pub(super) fn validate<'a>(script: &'a Script, errors: &mut Vec<ValidationError>) -> Layout<'a> {
    name(&script.name, script.source, errors);
    if !script.parent.is_empty() {
        name(&script.parent, script.source, errors);
        if script.name.eq_ignore_ascii_case(&script.parent) {
            error(
                errors,
                script.source,
                Kind::InvalidName(script.parent.clone()),
            );
        }
    }
    flags(script, errors);
    let mut layout = Layout::default();
    fields(script, &mut layout, errors);
    properties(script, &mut layout, errors);
    state_methods(script, errors);
    states(script, &mut layout, errors);
    layout
}

/// ABI identifiers include generated frame slots, but type names must remain
/// distinguishable from primitive spellings and array suffixes.
fn identifier(name: &str) -> bool {
    name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        && name
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_')
}

pub(super) fn name(value: &str, at: SourceSpan, errors: &mut Vec<ValidationError>) {
    if !identifier(value) {
        error(errors, at, Kind::InvalidName(value.into()));
    }
}

pub(super) fn storage_name(value: &str, at: SourceSpan, errors: &mut Vec<ValidationError>) {
    if value.eq_ignore_ascii_case("self")
        || value.eq_ignore_ascii_case("::State")
        || !identifier(value.strip_prefix("::").unwrap_or(value))
    {
        error(errors, at, Kind::InvalidName(value.into()));
    }
}

pub(super) fn value_type(
    ty: &Type,
    role: &'static str,
    at: SourceSpan,
    errors: &mut Vec<ValidationError>,
) {
    let item = if let Type::Array(item) = ty {
        item.as_ref()
    } else {
        ty
    };
    let valid = match item {
        Type::None | Type::Array(_) => false,
        Type::Object(name) => {
            identifier(name)
                && ![Type::Int, Type::Float, Type::Bool, Type::String, Type::None]
                    .iter()
                    .any(|primitive| name.eq_ignore_ascii_case(&primitive.spelling()))
        },
        Type::Int | Type::Bool | Type::Float | Type::String => true,
    };
    if !valid {
        error(
            errors,
            at,
            Kind::InvalidType {
                role,
                actual: ty.clone(),
            },
        );
    }
}

fn fields(script: &Script, layout: &mut Layout<'_>, errors: &mut Vec<ValidationError>) {
    check_capacity(
        errors,
        script.source,
        Capacity::Variables,
        script.variables.len(),
        script.target.max_variables,
    );
    for (index, variable) in script.variables.iter().enumerate() {
        storage_name(&variable.name, variable.source, errors);
        value_type(&variable.ty, "field", variable.source, errors);
        if layout
            .fields
            .insert(variable.name.to_ascii_lowercase(), SlotId::Field(index))
            .is_some()
        {
            error(
                errors,
                variable.source,
                Kind::DuplicateName(variable.name.clone()),
            );
        }
        if let Some(actual) = literal_type(&variable.initial, variable.source, errors) {
            expect_type(
                errors,
                variable.source,
                "field initializer",
                actual,
                &variable.ty,
            );
        } else {
            error(errors, variable.source, Kind::NonConstantInitializer);
        }
    }
    if script.parent.is_empty() && !script.external_slots.is_empty() {
        error(errors, script.source, Kind::MissingParent);
    }
    let mut owners = BTreeSet::new();
    for (index, slot) in script.external_slots.iter().enumerate() {
        name(&slot.owner, script.source, errors);
        if slot.owner.eq_ignore_ascii_case(&script.name) {
            error(errors, script.source, Kind::InvalidName(slot.owner.clone()));
        }
        storage_name(&slot.name, script.source, errors);
        value_type(&slot.ty, "inherited field", script.source, errors);
        unique(
            &mut owners,
            &format!("{}/{}", slot.owner, slot.name),
            script.source,
            errors,
        );
        // Ancestors arrive nearest first. A hidden field can remain in the
        // layout, but an instruction cannot select it by its unqualified name.
        layout
            .fields
            .entry(slot.name.to_ascii_lowercase())
            .or_insert(SlotId::Inherited(index));
    }
}

fn flags(script: &Script, errors: &mut Vec<ValidationError>) {
    let dialect = script.target.abi.flag_dialect();
    let standard = dialect.standard_flags();
    let mut names = BTreeSet::new();
    let mut mask = 0u32;
    for (flag, bit) in &script.flag_table {
        unique(&mut names, flag, script.source, errors);
        let bit_mask = 1u32.checked_shl(u32::from(*bit)).unwrap_or(0);
        if !dialect.is_identifier(flag)
            || *bit > script.target.max_user_flag_bit
            || bit_mask == 0
            || bit_mask & mask != 0
            || standard
                .iter()
                .any(|known| known.name.eq_ignore_ascii_case(flag) != (known.bit == *bit))
        {
            error(errors, script.source, Kind::InvalidFlags);
        }
        mask |= bit_mask;
    }
    let mut check = |bits: u32, scope, source| {
        if bits & !mask != 0
            || standard
                .iter()
                .any(|flag| bits & (1u32 << flag.bit) != 0 && !flag.applies_to(scope))
        {
            error(errors, source, Kind::InvalidFlags);
        }
    };
    check(script.flags, FlagScope::Script, script.source);
    for variable in &script.variables {
        check(variable.flags, FlagScope::Variable, variable.source);
    }
    for property in &script.properties {
        check(property.flags, FlagScope::Property, property.source);
        for accessor in property.getter.iter().chain(&property.setter) {
            check(accessor.flags, FlagScope::Function, accessor.source);
        }
    }
    for function in &script.functions {
        check(function.flags, FlagScope::Function, function.source);
    }
}

fn accessor(function: &Function, expected: &str) -> bool {
    function.name.eq_ignore_ascii_case(expected)
        && function.state.is_empty()
        && !function.is_global
        && !function.is_event
        && matches!(function.origin, FunctionOrigin::Source)
}

fn properties<'a>(script: &'a Script, layout: &mut Layout<'a>, errors: &mut Vec<ValidationError>) {
    check_capacity(
        errors,
        script.source,
        Capacity::Properties,
        script.properties.len(),
        script.target.max_properties,
    );
    for property in &script.properties {
        name(&property.name, property.source, errors);
        value_type(&property.ty, "property", property.source, errors);
        if layout
            .properties
            .insert(property.name.to_ascii_lowercase(), property)
            .is_some()
        {
            error(
                errors,
                property.source,
                Kind::DuplicateName(property.name.clone()),
            );
        }
        let valid = match property.auto_var {
            Some(SlotId::Field(index)) => {
                !property.read_only
                    && property.getter.is_none()
                    && property.setter.is_none()
                    && script
                        .variables
                        .get(index)
                        .is_some_and(|field| field.ty.same_type(&property.ty))
            },
            Some(_) => false,
            None => {
                (property.getter.is_some() || property.setter.is_some())
                    && !(property.read_only && property.setter.is_some())
            },
        };
        if !valid {
            error(errors, property.source, Kind::InvalidProperty);
        }
        if let Some(getter) = &property.getter
            && (!accessor(getter, "Get")
                || !getter.parameters.is_empty()
                || !getter.return_type.same_type(&property.ty))
        {
            error(errors, getter.source, Kind::InvalidProperty);
        }
        if let Some(setter) = &property.setter
            && (!accessor(setter, "Set")
                || setter.return_type != Type::None
                || !matches!(&setter.parameters[..], [value] if value.ty.same_type(&property.ty)))
        {
            error(errors, setter.source, Kind::InvalidProperty);
        }
    }
}

/// Both generated implementations are required, independent of their order.
/// A source function with the same name cannot substitute for either one.
fn state_methods(script: &Script, errors: &mut Vec<ValidationError>) {
    let expected = crate::state_methods(script.target.abi, script.source);
    let mut present = expected.each_ref().map(|_| false);
    for function in &script.functions {
        if let Some(index) = expected
            .iter()
            .position(|item| item.name.eq_ignore_ascii_case(&function.name))
        {
            present[index] = true;
            if function != &expected[index] {
                error(
                    errors,
                    function.source,
                    Kind::InvalidStateMethod(function.name.clone()),
                );
            }
        } else if matches!(function.origin, FunctionOrigin::Generated { .. }) {
            error(
                errors,
                function.source,
                Kind::InvalidStateMethod(function.name.clone()),
            );
        }
    }
    for (function, found) in expected.into_iter().zip(present) {
        if !found {
            error(
                errors,
                script.source,
                Kind::InvalidStateMethod(function.name),
            );
        }
    }
}

/// Count every actual method once, including the generated methods.
fn states<'a>(script: &'a Script, layout: &mut Layout<'a>, errors: &mut Vec<ValidationError>) {
    let mut states = BTreeMap::from([(String::new(), 0usize)]);
    for state in &script.state_names {
        name(state, script.source, errors);
        if states.insert(state.to_ascii_lowercase(), 0).is_some() {
            error(errors, script.source, Kind::DuplicateName(state.clone()));
        }
    }
    let target = &script.target;
    check_capacity(
        errors,
        script.source,
        Capacity::States,
        states.len(),
        target.max_states,
    );
    if !states.contains_key(&script.auto_state.to_ascii_lowercase()) {
        error(
            errors,
            script.source,
            Kind::InvalidState(script.auto_state.clone()),
        );
    }
    let mut names = BTreeSet::new();
    let mut globals = 0;
    for function in &script.functions {
        name(&function.name, function.source, errors);
        unique(
            &mut names,
            &format!("{}/{}", function.state, function.name),
            function.source,
            errors,
        );
        if function.is_global {
            if !function.state.is_empty() {
                error(
                    errors,
                    function.source,
                    Kind::GlobalInState(function.state.clone()),
                );
            }
            globals += 1;
            layout
                .globals
                .insert(function.name.to_ascii_lowercase(), function);
        } else if let Some(count) = states.get_mut(&function.state.to_ascii_lowercase()) {
            *count += 1;
            layout
                .methods
                .entry(function.name.to_ascii_lowercase())
                .or_insert(function);
        } else {
            error(
                errors,
                function.source,
                Kind::InvalidState(function.state.clone()),
            );
        }
    }
    check_capacity(
        errors,
        script.source,
        Capacity::GlobalFunctions,
        globals,
        target.max_global_functions,
    );
    for (state, count) in states {
        let (resource, limit) = if state.is_empty() {
            (Capacity::EmptyStateMembers, target.max_empty_state_members)
        } else {
            (
                Capacity::NamedStateMembers(state),
                target.max_named_state_members,
            )
        };
        check_capacity(errors, script.source, resource, count, limit);
    }
}
