//! Validate dispatch and operands. Only signatures present in this object
//! can be checked here. Foreign and inherited signatures were bound in HIR.
use super::{
    Access, Capacity, Function, Kind, SlotId, Type, Value, Verifier, check_capacity, declarations,
    expect_type,
};
use crate::skyrim::STATE_METHODS;

/// These methods have the same signature on every Skyrim script.
fn state_method(name: &str) -> bool {
    STATE_METHODS
        .iter()
        .any(|item| item.eq_ignore_ascii_case(name))
}

impl<'a> Verifier<'a, '_> {
    /// Is the operation addressed to an instance with a locally known layout?
    fn receiver(&mut self, receiver: &Value) -> bool {
        let Some(ty) = self.value(receiver) else {
            return false;
        };
        if let Type::Object(name) = &*ty {
            name.eq_ignore_ascii_case(&self.script.name)
        } else {
            self.issue(Kind::InvalidType {
                role: "instance receiver",
                actual: ty.into_owned(),
            });
            false
        }
    }

    fn method_signature(&mut self, name: &str) -> Option<&'a Function> {
        let key = name.to_ascii_lowercase();
        let target = self.layout.methods.get(&key).copied();
        if target.is_none() && self.layout.globals.contains_key(&key) {
            self.issue(Kind::InvalidCall(name.into()));
        }
        target
    }

    pub(super) fn method(&mut self, name: &str, receiver: &Value, dest: SlotId, args: &[Value]) {
        let target = if self.receiver(receiver) || state_method(name) {
            self.method_signature(name)
        } else {
            None
        };
        self.call(name, target, dest, args);
    }

    pub(super) fn global(&mut self, script: &str, name: &str, dest: SlotId, args: &[Value]) {
        declarations::name(script, self.at, self.errors);
        let target = if state_method(name) {
            self.issue(Kind::InvalidCall(name.into()));
            None
        } else if self.script.name.eq_ignore_ascii_case(script) {
            let key = name.to_ascii_lowercase();
            let target = self.layout.globals.get(&key).copied();
            if target.is_none() && self.layout.methods.contains_key(&key) {
                self.issue(Kind::InvalidCall(name.into()));
            }
            target
        } else {
            None
        };
        self.call(name, target, dest, args);
    }

    pub(super) fn parent(&mut self, name: &str, dest: SlotId, args: &[Value]) {
        if self.function.is_global {
            self.issue(Kind::InstanceInGlobal);
        }
        if self.script.parent.is_empty() {
            self.issue(Kind::MissingParent);
        }
        let target = if state_method(name) {
            self.method_signature(name)
        } else {
            None
        };
        self.call(name, target, dest, args);
    }

    fn call(&mut self, name: &str, target: Option<&Function>, dest: SlotId, args: &[Value]) {
        declarations::name(name, self.at, self.errors);
        check_capacity(
            self.errors,
            self.at,
            Capacity::CallArguments,
            args.len(),
            self.script.target.max_call_arguments,
        );
        let result = self.slot(dest, Access::CallResult);
        if let Some(target) = target {
            if args.len() != target.parameters.len() {
                self.issue(Kind::InvalidCall(name.into()));
            }
            if let Some(ty) = result
                && !ty.same_type(&target.return_type)
            {
                self.issue(Kind::TypeMismatch {
                    role: "call result slot",
                    expected: target.return_type.clone(),
                    actual: ty.into_owned(),
                });
            }
        }
        for (index, argument) in args.iter().enumerate() {
            let actual = self.value(argument);
            if let (Some(ty), Some(parameter)) = (
                actual,
                target.and_then(|function| function.parameters.get(index)),
            ) {
                expect_type(self.errors, self.at, "call argument", &ty, &parameter.ty);
            }
        }
    }

    pub(super) fn get(&mut self, name: &str, receiver: &Value, dest: SlotId) {
        declarations::name(name, self.at, self.errors);
        let slot = self.slot(dest, Access::Write);
        if self.receiver(receiver)
            && let Some(property) = self.layout.properties.get(&name.to_ascii_lowercase())
        {
            if property.getter.is_none() && property.auto_var.is_none() {
                self.issue(Kind::InvalidProperty);
            }
            if let Some(ty) = slot {
                expect_type(self.errors, self.at, "property read", &property.ty, &ty);
            }
        }
    }

    pub(super) fn set(&mut self, name: &str, receiver: &Value, value: &Value) {
        declarations::name(name, self.at, self.errors);
        let actual = self.value(value);
        if self.receiver(receiver)
            && let Some(property) = self.layout.properties.get(&name.to_ascii_lowercase())
        {
            if property.read_only || (property.setter.is_none() && property.auto_var.is_none()) {
                self.issue(Kind::InvalidProperty);
            }
            if let Some(ty) = actual {
                expect_type(
                    self.errors,
                    self.at,
                    "property assignment",
                    &ty,
                    &property.ty,
                );
            }
        }
    }
}
