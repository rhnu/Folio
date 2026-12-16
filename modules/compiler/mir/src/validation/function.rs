//! Frame layout, checked slot resolution and explicit control flow.
use std::borrow::Cow;

use super::{
    BTreeSet, BlockId, Capacity, Function, Layout, Script, SlotId, SourceSpan, Type,
    ValidationError, ValidationErrorKind as Kind, Value, check_capacity, declarations, error,
    expect_type, literal_type, unique,
};
use crate::{FunctionOrigin, Terminator};

mod members;
mod operations;

pub(super) fn validate(
    script: &Script,
    layout: &Layout<'_>,
    function: &Function,
    errors: &mut Vec<ValidationError>,
) {
    let at = function.source;
    check_capacity(
        errors,
        at,
        Capacity::FrameSlots,
        function.parameters.len() + function.locals.len(),
        script.target.max_frame_slots,
    );
    if function.return_type != Type::None {
        declarations::value_type(&function.return_type, "return", at, errors);
    }
    if function.is_event && (function.is_global || function.return_type != Type::None) {
        error(errors, at, Kind::InvalidEvent);
    }
    let mut frame = BTreeSet::new();
    for parameter in &function.parameters {
        declarations::value_type(&parameter.ty, "parameter", at, errors);
    }
    for local in &function.locals {
        if local.ty != Type::None {
            declarations::value_type(&local.ty, "local", at, errors);
        }
    }
    for local in function.parameters.iter().chain(&function.locals) {
        declarations::storage_name(&local.name, at, errors);
        unique(&mut frame, &local.name, at, errors);
    }
    if function.is_native {
        if !function.blocks.is_empty() {
            error(errors, at, Kind::NativeBody);
        }
    } else if function.blocks.is_empty() {
        error(errors, at, Kind::MissingBlock(BlockId(0)));
    }

    let mut verifier = Verifier {
        script,
        layout,
        function,
        frame,
        at,
        errors,
    };
    // Every block is serialized, including unreachable code. A terminator is
    // mandatory by construction, so no reachability walk is needed.
    for block in &function.blocks {
        for instruction in &block.instructions {
            verifier.at = instruction.source;
            verifier.operation(&instruction.op);
        }
        verifier.at = block.source;
        verifier.terminator(&block.terminator);
    }
}

struct Verifier<'a, 'ctx> {
    script: &'a Script,
    layout: &'ctx Layout<'a>,
    function: &'a Function,
    frame: BTreeSet<String>,
    at: SourceSpan,
    errors: &'ctx mut Vec<ValidationError>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Read,
    Write,
    CallResult,
}

impl<'a> Verifier<'a, '_> {
    fn issue(&mut self, kind: Kind) { error(self.errors, self.at, kind); }

    fn slot(&mut self, id: SlotId, access: Access) -> Option<Cow<'a, Type>> {
        let Some((name, ty)) = self.script.slot(self.function, id) else {
            self.issue(Kind::UnknownSlot(id));
            return None;
        };
        if self.function.is_global && !matches!(id, SlotId::Parameter(_) | SlotId::Local(_)) {
            self.issue(Kind::InstanceInGlobal);
        }
        match id {
            SlotId::SelfRef if access != Access::Read => self.issue(Kind::InvalidDestination),
            SlotId::State if self.function.origin == FunctionOrigin::Source => {
                self.issue(Kind::InvalidStateAccess);
            },
            SlotId::Field(_) | SlotId::Inherited(_) => {
                let key = name.to_ascii_lowercase();
                if self.frame.contains(&key) || self.layout.fields.get(&key) != Some(&id) {
                    self.issue(Kind::ShadowedSlot {
                        slot: id,
                        name: name.into(),
                    });
                }
            },
            _ => {},
        }
        // A void temporary is a sink for an ignored call result, never a value.
        if *ty == Type::None && access != Access::CallResult {
            self.issue(Kind::InvalidType {
                role: "storage operand",
                actual: Type::None,
            });
            return None;
        }
        Some(ty)
    }

    fn value(&mut self, value: &Value) -> Option<Cow<'a, Type>> {
        match value {
            Value::Slot(id) => self.slot(*id, Access::Read),
            literal => literal_type(literal, self.at, self.errors).map(Cow::Borrowed),
        }
    }

    fn require(&mut self, value: &Value, expected: &Type, role: &'static str) {
        if let Some(actual) = self.value(value) {
            expect_type(self.errors, self.at, role, &actual, expected);
        }
    }

    fn destination(&mut self, id: SlotId, result: &Type) {
        if let Some(ty) = self.slot(id, Access::Write) {
            expect_type(self.errors, self.at, "destination", result, &ty);
        }
    }

    fn edge(&mut self, target: BlockId) {
        if target.0 >= self.function.blocks.len() {
            self.issue(Kind::MissingBlock(target));
        }
    }

    fn terminator(&mut self, terminator: &Terminator) {
        match terminator {
            Terminator::Return(value) => {
                self.require(value, &self.function.return_type, "return value");
            },
            Terminator::Goto(target) => self.edge(*target),
            Terminator::Branch {
                condition,
                when_true,
                when_false,
            } => {
                self.require(condition, &Type::Bool, "branch condition");
                self.edge(*when_true);
                self.edge(*when_false);
            },
        }
    }
}
