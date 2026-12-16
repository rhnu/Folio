//! Script declaration, storage, and body assembly for target legalization.
use super::{
    Decision, Diagnostic, FlagScope, Function, FunctionLowerer, Instruction, MemberKind, Op,
    Outcome, Property, Script, Symbol, TargetProfile, UserFlag, Variable, default_value, flag_bits,
    literal, member_name, reject, type_name,
};

/// Lower variable and property declarations before attaching executable bodies.
pub(super) fn lower_members(
    source: &folio_hir::Script,
    user_flags: &[UserFlag],
    script: &mut Script,
    errors: &mut Vec<Diagnostic>,
) {
    for member in &source.members {
        let Some(ty) = type_name(&member.ty) else {
            errors.push(reject(
                "target.invalid-type",
                "type cannot be represented in Skyrim PEX",
                member.span,
            ));
            continue;
        };
        let Some(member_name) = member_name(&member.symbol) else {
            continue;
        };
        if matches!(member.kind, MemberKind::Function { .. })
            && folio_mir::STATE_METHODS
                .iter()
                .any(|name| member_name.eq_ignore_ascii_case(name))
        {
            errors.push(reject(
                "target.reserved-state-method",
                "GetState and GotoState are compiler-provided methods",
                member.span,
            ));
            continue;
        }
        match &member.kind {
            MemberKind::Variable => {
                let initial = if let Some(text) = &member.initial_literal {
                    if let Some(value) = literal(text, &member.ty) {
                        value
                    } else {
                        errors.push(reject(
                            "target.variable-initializer",
                            "variable initial value must be a representable constant",
                            member.span,
                        ));
                        continue;
                    }
                } else {
                    default_value(&member.ty)
                };
                script.variables.push(Variable {
                    name: member_name.into(),
                    ty,
                    initial,
                    flags: flag_bits(
                        &member.flags,
                        user_flags,
                        FlagScope::Variable,
                        member.span,
                        errors,
                    ),
                    source: member.span,
                });
            },
            MemberKind::Property { auto, read_only } => lower_property(
                member,
                member_name,
                ty,
                (*auto, *read_only),
                user_flags,
                script,
                errors,
            ),
            MemberKind::Function { .. } => {},
            MemberKind::UnknownCallable { .. } => errors.push(reject(
                "lowering.unknown-callable",
                "source callable must be identified as an event or function",
                member.span,
            )),
        }
    }
}

/// Attach analyzed bodies to their already-created MIR declarations.
pub(super) fn lower_bodies(
    source: &folio_hir::Script,
    target: TargetProfile,
    user_flags: &[UserFlag],
    script: &mut Script,
    errors: &mut Vec<Diagnostic>,
) {
    let mut bodies = vec![None; source.members.len()];
    for body in &source.bodies {
        let index = body.member.0;
        if !source
            .members
            .get(index)
            .is_some_and(|member| matches!(member.kind, MemberKind::Function { .. }))
            || bodies[index].replace(body).is_some()
        {
            errors.push(reject(
                "lowering.missing-member",
                "body requires a unique callable declaration",
                script.source,
            ));
        }
    }
    let layout = super::function::Layout::new(source);
    for (index, member) in source.members.iter().enumerate() {
        let MemberKind::Function { native, .. } = member.kind else {
            continue;
        };
        let empty;
        let body = match bodies[index] {
            Some(body) => body,
            None if native => {
                empty = folio_hir::Body {
                    member: folio_hir::MemberId(index),
                    nodes: folio_hir::BodyNodes::default(),
                    entry: Vec::new(),
                };
                &empty
            },
            None => {
                errors.push(reject(
                    "lowering.missing-body",
                    "non-native callable requires an analyzed body",
                    member.span,
                ));
                continue;
            },
        };
        let mut function = match FunctionLowerer::new(&layout, member, body, target, user_flags) {
            Ok(function) => function,
            Err(error) => {
                errors.push(error);
                continue;
            },
        };
        function.lower();
        let (function, mut function_errors, decisions) = function.finish();
        errors.append(&mut function_errors);
        script.decisions.extend(decisions);
        if let Some(function) = function {
            if let Symbol::PropertyAccessor { property, name, .. } = &member.symbol {
                if let Some(item) = script
                    .properties
                    .iter_mut()
                    .find(|item| item.name.eq_ignore_ascii_case(property))
                {
                    if name.eq_ignore_ascii_case("get") {
                        item.getter = Some(function);
                    } else if name.eq_ignore_ascii_case("set") {
                        item.setter = Some(function);
                    }
                }
            } else {
                script.functions.push(function);
            }
        }
    }
}

/// Materialize an Auto property or the accessor declaration for a manual property.
fn lower_property(
    member: &folio_hir::MemberFact,
    member_name: &str,
    ty: String,
    form: (bool, bool),
    user_flags: &[UserFlag],
    script: &mut Script,
    errors: &mut Vec<Diagnostic>,
) {
    let (auto, read_only) = form;

    if read_only
        && member.flags.iter().any(|flag| {
            user_flags.iter().any(|definition| {
                definition.name.eq_ignore_ascii_case(flag)
                    && definition.applies_to(FlagScope::Variable)
                    && !definition.applies_to(FlagScope::Property)
            })
        })
    {
        errors.push(reject(
            "target.read-only-storage-flag",
            "AutoReadOnly has no variable storage for this flag",
            member.span,
        ));
        return;
    }
    if read_only && (!auto || member.initial_literal.is_none()) {
        errors.push(reject(
            "target.property-initializer",
            "AutoReadOnly requires an initialized generated property",
            member.span,
        ));
        return;
    }
    let auto_var = (auto && !read_only).then(|| format!("::{member_name}_var"));
    let getter = if auto {
        lower_auto_property(
            member,
            member_name,
            &ty,
            read_only,
            user_flags,
            script,
            errors,
        )
    } else {
        Ok(None)
    };
    let Ok(getter) = getter else {
        return;
    };
    script.properties.push(Property {
        name: member_name.into(),
        ty,
        auto_var,
        read_only,
        getter,
        setter: None,
        flags: flag_bits(
            &member.flags,
            user_flags,
            FlagScope::Property,
            member.span,
            errors,
        ),
        source: member.span,
    });
    if read_only {
        script.decisions.push(Decision {
            feature: "read-only-property",
            outcome: Outcome::Lowered {
                rule: "constant-getter",
            },
            source: member.span,
        });
    }
}

/// Emit a literal-returning getter or mutable backing slot for an Auto property.
fn lower_auto_property(
    member: &folio_hir::MemberFact,
    member_name: &str,
    ty: &str,
    read_only: bool,
    user_flags: &[UserFlag],
    script: &mut Script,
    errors: &mut Vec<Diagnostic>,
) -> Result<Option<Function>, ()> {
    let mut getter = None;
    {
        let initial = if let Some(text) = &member.initial_literal {
            if let Some(value) = literal(text, &member.ty) {
                value
            } else {
                errors.push(reject(
                    "target.property-initializer",
                    "property initial value must be a representable constant",
                    member.span,
                ));
                return Err(());
            }
        } else {
            default_value(&member.ty)
        };
        if read_only {
            // A source constant is represented by executable getter
            // code rather than a mutable slot in the saved object.
            getter = Some(Function {
                name: "Get".into(),
                state: String::new(),
                return_type: ty.to_owned(),
                parameters: Vec::new(),
                locals: Vec::new(),
                instructions: vec![Instruction {
                    op: Op::Return(initial),
                    source: member.span,
                }],
                flags: 0,
                is_global: false,
                is_native: false,
                is_event: false,
                source: member.span,
            });
        } else {
            script.variables.push(Variable {
                name: format!("::{member_name}_var"),
                ty: ty.to_owned(),
                initial,
                flags: flag_bits(
                    &member.flags,
                    user_flags,
                    FlagScope::Variable,
                    member.span,
                    errors,
                ),
                source: member.span,
            });
        }
    }
    Ok(getter)
}
