//! Synthetic HIR inputs and an independent minimal MIR evaluator.
use std::collections::HashMap;

use folio_hir::{MemberFact, MemberKind, MemberNamespace, ParameterDefault, ParameterFact, Type};
use folio_lowering::lower_script;
use folio_mir::{BinaryOp, BlockId, Op, Script, SlotId, Terminator, UnaryOp, Value};
use folio_profiles::TargetProfile;

use super::{
    hir::{at, callable, symbol},
    mir::source_function,
};

pub(super) fn combine() -> MemberFact {
    let mut member = callable("Combine", Type::Int, true);
    member.parameters = vec![
        ParameterFact {
            name: "a".into(),
            ty: Type::Int,
            default: ParameterDefault::Required,
            span: at(),
        },
        ParameterFact {
            name: "b".into(),
            ty: Type::Int,
            default: ParameterDefault::Literal("2".into()),
            span: at(),
        },
    ];
    member
}

pub(super) fn lower(source: &folio_hir::Script) -> Script {
    lower_script(source, TargetProfile::skyrim_se(), &[]).expect("synthetic test input is valid")
}

pub(super) fn with_field(source: &mut folio_hir::Script) {
    source.members.push(MemberFact {
        symbol: symbol(MemberNamespace::Variable, "x"),
        kind: MemberKind::Variable,
        ty: Type::Int,
        parameters: vec![],
        flags: vec![],
        initial_literal: Some("3".into()),
        span: at(),
    });
    source.members.push(callable("SetX", Type::Int, true));
}

pub(super) fn field(script: &Script, name: &str) -> SlotId {
    let index = script
        .variables
        .iter()
        .position(|field| field.name == name)
        .unwrap_or_else(|| panic!("missing field {name}"));
    SlotId::Field(index)
}

// This deliberately tiny evaluator implements only the operations needed by
// these semantic examples. Calls have specified test effects; no Papyrus parser,
// PEX codec or production expression evaluator participates in the oracle.
pub(super) struct Machine {
    pub(super) slots: HashMap<SlotId, Value>,
    pub(super) ticks: i32,
}

impl Machine {
    fn value(&self, value: &Value) -> Value {
        match value {
            Value::Slot(slot) => self
                .slots
                .get(slot)
                .unwrap_or_else(|| panic!("unset {slot:?}"))
                .clone(),
            other => other.clone(),
        }
    }

    /// Evaluate the small synthetic native API used by ordering tests.
    fn call(&mut self, script: &Script, name: &str, args: &[Value]) -> Value {
        match name {
            "Tick" => {
                self.ticks += 1;
                Value::Int(self.ticks)
            },
            "Mark" => {
                self.ticks += 1;
                Value::Bool(true)
            },
            "SetX" => {
                self.slots.insert(field(script, "x"), Value::Int(9));
                Value::Int(5)
            },
            "Combine" => {
                let (Value::Int(a), Value::Int(b)) = (self.value(&args[0]), self.value(&args[1]))
                else {
                    panic!("non-int arguments");
                };
                Value::Int(a * 10 + b)
            },
            _ => panic!("unexpected test call {name}"),
        }
    }

    fn execute(&mut self, script: &Script, op: &Op) {
        let (destination, result) = match op {
            Op::Assign(dest, value) => (*dest, self.value(value)),
            Op::Binary {
                operator: BinaryOp::AddInt,
                dest,
                left,
                right,
            } => {
                let (Value::Int(left), Value::Int(right)) = (self.value(left), self.value(right))
                else {
                    panic!("non-int add");
                };
                (*dest, Value::Int(left + right))
            },
            Op::Binary {
                operator: BinaryOp::Eq,
                dest,
                left,
                right,
            } => (*dest, Value::Bool(self.value(left) == self.value(right))),
            Op::Unary {
                operator: UnaryOp::Not,
                dest,
                value,
            } => {
                let Value::Bool(value) = self.value(value) else {
                    panic!("non-bool not");
                };
                (*dest, Value::Bool(!value))
            },
            Op::CallMethod {
                name, dest, args, ..
            } => (*dest, self.call(script, name, args)),
            other => panic!("unsupported test operation {other:?}"),
        };
        self.slots.insert(destination, result);
    }

    pub(super) fn run(script: &Script) -> (Value, Self) {
        let mut machine = Self {
            slots: script
                .variables
                .iter()
                .enumerate()
                .map(|(index, variable)| (SlotId::Field(index), variable.initial.clone()))
                .collect(),
            ticks: 0,
        };
        let function = source_function(script, "Use");
        let mut next = BlockId(0);
        for _ in 0..500 {
            let block = &function.blocks[next.0];
            for instruction in &block.instructions {
                machine.execute(script, &instruction.op);
            }
            next = match &block.terminator {
                Terminator::Return(value) => return (machine.value(value), machine),
                Terminator::Goto(target) => *target,
                Terminator::Branch {
                    condition,
                    when_true,
                    when_false,
                } => {
                    let Value::Bool(value) = machine.value(condition) else {
                        panic!("non-bool branch");
                    };
                    if value { *when_true } else { *when_false }
                },
            };
        }
        panic!("test flow did not terminate");
    }
}
