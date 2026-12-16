//! Synthetic HIR inputs and an independent minimal MIR evaluator.
use std::collections::BTreeMap;

use folio_hir::{MemberFact, MemberKind, MemberNamespace, ParameterDefault, ParameterFact, Type};
use folio_lowering::lower_script;
use folio_mir::{BinaryOp, Op, Script, UnaryOp, Value};
use folio_profiles::TargetProfile;

use super::hir::{at, callable, symbol};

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

// This deliberately tiny evaluator implements only the operations needed by
// these semantic examples. Calls have specified test effects; no Papyrus parser,
// PEX codec or production expression evaluator participates in the oracle.
pub(super) struct Machine {
    pub(super) slots: BTreeMap<String, Value>,
    pub(super) ticks: i32,
}

impl Machine {
    fn value(&self, value: &Value) -> Value {
        match value {
            Value::Identifier(name) => self
                .slots
                .get(name)
                .unwrap_or_else(|| panic!("unset {name}"))
                .clone(),
            other => other.clone(),
        }
    }

    fn put(&mut self, destination: &Value, value: Value) {
        let Value::Identifier(name) = destination else {
            panic!("non-slot destination");
        };
        self.slots.insert(name.clone(), value);
    }

    /// Evaluate the small synthetic native API used by ordering tests.
    fn call(&mut self, name: &str, args: &[Value]) -> Value {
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
                self.slots.insert("x".into(), Value::Int(9));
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

    pub(super) fn run(script: &Script) -> (Value, Self) {
        let mut machine = Self {
            slots: script
                .variables
                .iter()
                .map(|variable| (variable.name.clone(), variable.initial.clone()))
                .collect(),
            ticks: 0,
        };
        let function = script
            .functions
            .iter()
            .find(|function| function.name == "Use")
            .expect("synthetic test input is valid");
        let labels = function
            .instructions
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                if let Op::Label(label) = item.op {
                    Some((label, index))
                } else {
                    None
                }
            })
            .collect::<BTreeMap<_, _>>();
        let mut pc = 0;
        for _ in 0..500 {
            let op = &function.instructions[pc].op;
            pc += 1;
            match op {
                Op::Assign(destination, value) => machine.put(destination, machine.value(value)),
                Op::Label(_) => {},
                Op::Jump(label) => pc = labels[label],
                Op::JumpIf {
                    when_true,
                    condition,
                    target,
                } => {
                    let Value::Bool(value) = machine.value(condition) else {
                        panic!("non-bool branch");
                    };
                    if value == *when_true {
                        pc = labels[target];
                    }
                },
                Op::Binary {
                    operator: BinaryOp::AddInt,
                    dest,
                    left,
                    right,
                } => {
                    let (Value::Int(left), Value::Int(right)) =
                        (machine.value(left), machine.value(right))
                    else {
                        panic!("non-int add");
                    };
                    machine.put(dest, Value::Int(left + right));
                },
                Op::Binary {
                    operator: BinaryOp::Eq,
                    dest,
                    left,
                    right,
                } => {
                    machine.put(
                        dest,
                        Value::Bool(machine.value(left) == machine.value(right)),
                    );
                },
                Op::Unary {
                    operator: UnaryOp::Not,
                    dest,
                    value,
                } => {
                    let Value::Bool(value) = machine.value(value) else {
                        panic!("non-bool not");
                    };
                    machine.put(dest, Value::Bool(!value));
                },
                Op::CallMethod {
                    name, dest, args, ..
                } => {
                    let value = machine.call(name, args);
                    machine.put(dest, value);
                },
                Op::Return(value) => return (machine.value(value), machine),
                other => panic!("unsupported test operation {other:?}"),
            }
        }
        panic!("test flow did not terminate");
    }
}
