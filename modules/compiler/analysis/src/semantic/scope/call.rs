//! Callable argument binding, defaults, and intrinsic signatures.
use folio_hir::{Argument, CallTarget, Dispatch};

use super::{
    BTreeSet, Diagnostic, ExprId, ExpressionKind, MemberNamespace, ParameterDefault, Scope,
    Severity, SourceSpan, Symbol, Type, key, missing_argument_literal,
};

pub(super) struct CheckedCall {
    pub target: CallTarget,
    pub defaults: Vec<Option<(Type, String)>>,
}

impl Scope<'_> {
    pub(super) fn check_call(
        &mut self,
        callee: ExprId,
        args: &mut [Argument],
        location: SourceSpan,
    ) -> Option<CheckedCall> {
        let fact = &self.nodes[callee];
        let receiver = match &fact.kind {
            ExpressionKind::Reference(_) => None,
            ExpressionKind::Member { owner, .. } => Some(*owner),
            _ => {
                self.issue(
                    "semantic.not-callable",
                    "a call must name a function or event directly",
                    fact.span,
                );
                return None;
            },
        };
        let Some(binding) = &fact.binding else {
            if fact.ty != Type::Error {
                self.issue(
                    "semantic.not-callable",
                    "expression is not callable",
                    fact.span,
                );
            }
            return None;
        };
        let mut dispatch = if receiver.is_some_and(|id| {
            matches!(
                self.nodes[id].binding.as_ref().map(|b| &b.symbol),
                Some(Symbol::ParentReceiver { .. })
            )
        }) {
            Dispatch::Parent
        } else {
            Dispatch::Method { receiver }
        };
        let member = match &binding.symbol {
            Symbol::Member {
                script,
                name,
                namespace: MemberNamespace::Callable,
            } => self
                .world
                .scripts
                .get(&key(script))
                .and_then(|owner| owner.members.callables.get(&key(name)))
                .map(|member| (script, member)),
            Symbol::StateMember {
                script,
                state,
                name,
            } => self
                .world
                .scripts
                .get(&key(script))
                .and_then(|owner| owner.states.get(&key(state)))
                .and_then(|members| members.get(&key(name)))
                .map(|member| (script, member)),
            Symbol::Intrinsic { name } => {
                let signature =
                    crate::intrinsic_signature(name, receiver.map(|owner| &self.nodes[owner].ty))?;
                return Some(self.bind_intrinsic(signature, receiver, dispatch, args, location));
            },
            _ => None,
        };
        let Some((owner, member)) = member else {
            self.issue(
                "semantic.not-callable",
                "expression is not callable",
                location,
            );
            return None;
        };
        if member.global {
            dispatch = Dispatch::Global {
                script: owner.clone(),
            };
        }
        Some(self.bind_arguments(
            member.name.clone(),
            dispatch,
            &member.parameters,
            args,
            location,
        ))
    }

    fn bind_intrinsic(
        &mut self,
        signature: crate::IntrinsicSignature,
        receiver: Option<ExprId>,
        mut dispatch: Dispatch,
        args: &mut [Argument],
        location: SourceSpan,
    ) -> CheckedCall {
        if let Some(array) = receiver
            && matches!(self.nodes[array].ty, Type::Array(_))
        {
            dispatch = Dispatch::ArrayFind {
                array,
                reverse: signature.name.eq_ignore_ascii_case("rfind"),
            };
        }
        let parameters = signature
            .parameters
            .into_iter()
            .map(|(name, ty, default)| {
                (
                    name,
                    ty,
                    default.map_or(ParameterDefault::Required, ParameterDefault::Literal),
                )
            })
            .collect::<Vec<_>>();
        self.bind_arguments(signature.name, dispatch, &parameters, args, location)
    }

    fn bind_arguments(
        &mut self,
        name: String,
        dispatch: Dispatch,
        parameters: &[(String, Type, ParameterDefault)],
        args: &mut [Argument],
        location: SourceSpan,
    ) -> CheckedCall {
        let mut used = BTreeSet::new();
        let mut saw_named = false;
        for (index, arg) in args.iter_mut().enumerate() {
            let name = arg.label.as_ref().map(|label| label.text.as_str());
            let at = arg
                .label
                .as_ref()
                .map_or(self.nodes[arg.value].span, |label| label.span);
            let ordinal = if let Some(name) = name {
                saw_named = true;
                parameters
                    .iter()
                    .position(|(parameter, ..)| parameter.eq_ignore_ascii_case(name))
            } else {
                if saw_named {
                    self.issue(
                        "semantic.positional-after-named",
                        "positional argument follows named argument",
                        at,
                    );
                }
                Some(index)
            };
            let Some(ordinal) = ordinal.filter(|ordinal| *ordinal < parameters.len()) else {
                self.issue(
                    "semantic.unknown-argument",
                    format!("unknown or extra argument {}", name.unwrap_or("")),
                    at,
                );
                continue;
            };
            if !used.insert(ordinal) {
                self.issue(
                    "semantic.duplicate-argument",
                    "parameter supplied more than once",
                    at,
                );
                continue;
            }
            self.expect(arg.value, &parameters[ordinal].1, "semantic.argument-type");
            arg.parameter = Some(ordinal);
        }
        CheckedCall {
            target: CallTarget {
                name,
                dispatch,
                parameters: parameters.iter().map(|(_, ty, _)| ty.clone()).collect(),
            },
            defaults: self.call_defaults(parameters, &used, location),
        }
    }

    /// Returns declaration-order values for omitted parameters and reports each required gap.
    fn call_defaults(
        &mut self,
        parameters: &[(String, Type, ParameterDefault)],
        used: &BTreeSet<usize>,
        location: SourceSpan,
    ) -> Vec<Option<(Type, String)>> {
        parameters
            .iter()
            .enumerate()
            .map(|(index, (name, ty, declared))| {
                if used.contains(&index) {
                    return None;
                }
                if matches!(declared, ParameterDefault::Unknown) {
                    self.issue(
                        "semantic.default-unavailable",
                        format!("declaration does not record whether argument {name} has a default; provide it explicitly"),
                        location,
                    );
                    return None;
                }
                if let ParameterDefault::Literal(value) = declared {
                    return Some((ty.clone(), value.clone()));
                }
                if self.fill_missing_arguments
                    && let Some(value) = missing_argument_literal(ty)
                {
                    tracing::debug!(parameter = %name, ?ty, "filled required call argument");
                    self.diagnostics.push(
                        Diagnostic::new(
                            "semantic.argument-defaulted",
                            Severity::Warning,
                            format!("required argument {name} omitted; using {value}"),
                        )
                        .at(location),
                    );
                    return Some((ty.clone(), value.into()));
                }
                self.issue(
                    "semantic.argument-count",
                    format!("required argument {name} missing"),
                    location,
                );
                None
            })
            .collect()
    }
}
