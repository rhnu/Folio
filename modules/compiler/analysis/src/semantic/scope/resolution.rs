//! Name and member lookup with the existing binding precedence.
use super::{
    Access, Binding, ExpressionFact, MemberKind, NameRef, Scope, Symbol, Type, key,
    lookup_callable_member, lookup_member, lookup_state_member, state_runtime_intrinsic_type,
};

impl Scope<'_> {
    pub(super) fn resolve_name(
        &mut self,
        name: &NameRef,
        access: Access,
    ) -> (Type, Option<Binding>) {
        if let Some(local) = self.locals.get(&key(&name.text)) {
            return (
                local.ty.clone(),
                Some(Binding {
                    name: name.clone(),
                    symbol: local.symbol.clone(),
                    definition: Some(local.definition),
                }),
            );
        }
        if let Some(receiver) = self.resolve_receiver(name) {
            return receiver;
        }
        // These methods are emitted by the compiler and have fixed signatures;
        // External declarations cannot redefine their meaning.
        if let Some(ty) = state_runtime_intrinsic_type(&name.text) {
            if self.member.global {
                self.issue(
                    "semantic.instance-member",
                    "state runtime methods require an instance",
                    name.span,
                );
                return (Type::Error, None);
            }
            return (
                ty,
                Some(Binding {
                    name: name.clone(),
                    symbol: Symbol::Intrinsic {
                        name: name.text.clone(),
                    },
                    definition: None,
                }),
            );
        }
        if let Some(state) = &self.state
            && let Some((owner, member)) =
                lookup_state_member(self.world, &self.script.name, state, &name.text)
        {
            return (
                member.ty.clone(),
                Some(Binding {
                    name: name.clone(),
                    symbol: Symbol::StateMember {
                        script: owner.name.clone(),
                        state: state.clone(),
                        name: member.name.clone(),
                    },
                    definition: member.definition,
                }),
            );
        }
        if let Some((owner, member)) =
            self.resolve_script_member(&self.script.name, &name.text, access)
        {
            if self.member.global && !member.global {
                self.issue(
                    "semantic.instance-member",
                    "instance member requires an explicit receiver in a global function",
                    name.span,
                );
                return (Type::Error, None);
            }
            return (
                member.ty.clone(),
                Some(Binding {
                    name: name.clone(),
                    symbol: Symbol::Member {
                        script: owner.name.clone(),
                        name: member.name.clone(),
                    },
                    definition: member.definition,
                }),
            );
        }
        if let Some(script) = self.world.scripts.get(&key(&name.text)) {
            return (
                Type::Script(script.name.clone()),
                Some(Binding {
                    name: name.clone(),
                    symbol: Symbol::Script(script.name.clone()),
                    definition: script.definition,
                }),
            );
        }
        self.resolve_imported_name(name)
    }

    fn resolve_receiver(&mut self, name: &NameRef) -> Option<(Type, Option<Binding>)> {
        if name.text.eq_ignore_ascii_case("self") {
            if self.member.global {
                self.issue(
                    "semantic.instance-member",
                    "Self is not available in a global function",
                    name.span,
                );
                return Some((Type::Error, None));
            }
            return Some((
                Type::Script(self.script.name.clone()),
                Some(Binding {
                    name: name.clone(),
                    symbol: Symbol::Script(self.script.name.clone()),
                    definition: self.script.definition,
                }),
            ));
        }
        if name.text.eq_ignore_ascii_case("parent")
            && let Some(parent) = &self.script.parent
        {
            return Some((
                Type::Script(parent.clone()),
                Some(Binding {
                    name: name.clone(),
                    symbol: Symbol::ParentReceiver {
                        script: parent.clone(),
                    },
                    definition: self
                        .world
                        .scripts
                        .get(&key(parent))
                        .and_then(|script| script.definition),
                }),
            ));
        }
        None
    }

    fn resolve_script_member<'a>(
        &'a self,
        script: &str,
        name: &str,
        access: Access,
    ) -> Option<(&'a super::super::ScriptInfo, &'a super::MemberInfo)> {
        if access == Access::Callee
            && let Some(callable) = lookup_callable_member(self.world, script, name)
        {
            return Some(callable);
        }
        lookup_member(self.world, script, name)
    }

    /// Imported globals participate only after local, instance, and script lookup.
    fn resolve_imported_name(&mut self, name: &NameRef) -> (Type, Option<Binding>) {
        let imported = self
            .imports
            .iter()
            .filter_map(|script| lookup_callable_member(self.world, script, &name.text))
            .filter(|(_, member)| member.global)
            .collect::<Vec<_>>();
        if let [(owner, member)] = imported.as_slice() {
            return (
                member.ty.clone(),
                Some(Binding {
                    name: name.clone(),
                    symbol: Symbol::Member {
                        script: owner.name.clone(),
                        name: member.name.clone(),
                    },
                    definition: member.definition,
                }),
            );
        }
        if imported.len() > 1 {
            self.issue(
                "semantic.ambiguous-import",
                format!("ambiguous imported member {}", name.text),
                name.span,
            );
        } else {
            self.issue(
                "semantic.unknown-name",
                format!("unknown name {}", name.text),
                name.span,
            );
        }
        (Type::Error, None)
    }

    pub(super) fn resolve_member(
        &mut self,
        owner: &ExpressionFact,
        name: &NameRef,
        access: Access,
    ) -> (Type, Option<Binding>) {
        if let Type::Array(_) = &owner.ty
            && let Some(signature) = crate::intrinsic_signature(&name.text, Some(&owner.ty))
        {
            return (
                signature.result,
                signature.callable.then(|| Binding {
                    name: name.clone(),
                    symbol: Symbol::Intrinsic {
                        name: name.text.clone(),
                    },
                    definition: None,
                }),
            );
        }
        let Type::Script(script_name) = &owner.ty else {
            if owner.ty != Type::Error {
                self.issue(
                    "semantic.no-member",
                    format!("type {:?} has no member {}", owner.ty, name.text),
                    name.span,
                );
            }
            return (Type::Error, None);
        };
        if let Some(resolved) = self.resolve_state_intrinsic(owner, name) {
            return resolved;
        }
        let Some((script, member)) = self.resolve_script_member(script_name, &name.text, access)
        else {
            if self.world.scripts.contains_key(&key(script_name)) {
                self.issue(
                    "semantic.unknown-member",
                    format!("unknown member {}", name.text),
                    name.span,
                );
            }
            return (Type::Error, None);
        };
        if matches!(
            owner.binding.as_ref().map(|binding| &binding.symbol),
            Some(Symbol::ParentReceiver { .. })
        ) && !matches!(
            member.kind,
            MemberKind::Function | MemberKind::Event | MemberKind::UnknownCallable
        ) {
            self.issue(
                "semantic.parent-context",
                "Parent is only a function call receiver",
                name.span,
            );
            return (Type::Error, None);
        }
        if owner.is_script_qualifier() && !member.global {
            self.issue(
                "semantic.instance-member",
                format!("{} requires an instance", name.text),
                name.span,
            );
            return (Type::Error, None);
        }
        if !owner.is_script_qualifier() && member.global {
            self.issue(
                "semantic.global-member",
                "global function requires a script qualifier",
                name.span,
            );
            return (Type::Error, None);
        }
        if member.kind == MemberKind::Variable
            && !owner.binding.as_ref().is_some_and(|binding| {
                matches!(binding.symbol, Symbol::Script(_))
                    && binding.name.text.eq_ignore_ascii_case("self")
            })
        {
            self.issue(
                "semantic.foreign-variable",
                "script variables can only be accessed through Self",
                name.span,
            );
            return (Type::Error, None);
        }
        (
            member.ty.clone(),
            Some(Binding {
                name: name.clone(),
                symbol: Symbol::Member {
                    script: script.name.clone(),
                    name: member.name.clone(),
                },
                definition: member.definition,
            }),
        )
    }

    /// Compiler-defined state methods require an instance receiver.
    fn resolve_state_intrinsic(
        &mut self,
        owner: &ExpressionFact,
        name: &NameRef,
    ) -> Option<(Type, Option<Binding>)> {
        let ty = state_runtime_intrinsic_type(&name.text)?;
        if owner.is_script_qualifier() {
            self.issue(
                "semantic.instance-member",
                "state runtime methods require an instance",
                name.span,
            );
            return Some((Type::Error, None));
        }
        Some((
            ty,
            Some(Binding {
                name: name.clone(),
                symbol: Symbol::Intrinsic {
                    name: name.text.clone(),
                },
                definition: None,
            }),
        ))
    }
}
