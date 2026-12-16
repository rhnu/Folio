//! Compiler-provided methods of the Skyrim object ABI, assembled as ordinary MIR.
use crate::{
    BasicBlock, Function, FunctionOrigin, Instruction, Local, Op, SlotId, SourceSpan, Terminator,
    Type, Value,
};

pub const STATE_METHODS: [&str; 2] = ["GetState", "GotoState"];

/// `GotoState` dispatches the exit callback under the old state and the entry
/// callback under the new state. Each callback can re-enter the object.
pub fn state_methods(source: SourceSpan) -> [Function; 2] {
    let [get, goto] = STATE_METHODS;
    let common =
        |name: &str, documentation, return_type, parameters, locals, instructions, ret| Function {
            name: name.into(),
            state: String::new(),
            return_type,
            parameters,
            locals,
            blocks: vec![BasicBlock {
                instructions,
                terminator: Terminator::Return(ret),
                source,
            }],
            origin: FunctionOrigin::Generated { documentation },
            flags: 0,
            is_global: false,
            is_native: false,
            is_event: false,
            source,
        };
    let callback = |name: &str| Instruction {
        op: Op::CallMethod {
            name: name.into(),
            receiver: Value::Slot(SlotId::SelfRef),
            dest: SlotId::Local(0),
            args: vec![],
        },
        source,
    };
    [
        common(
            get,
            "Function that returns the current state",
            Type::String,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Value::Slot(SlotId::State),
        ),
        common(
            goto,
            "Function that switches this object to the specified state",
            Type::None,
            vec![Local {
                name: "asNewState".into(),
                ty: Type::String,
            }],
            vec![Local {
                name: "::NoneVar".into(),
                ty: Type::None,
            }],
            vec![
                callback("onEndState"),
                Instruction {
                    op: Op::Assign(SlotId::State, Value::Slot(SlotId::Parameter(0))),
                    source,
                },
                callback("onBeginState"),
            ],
            Value::None,
        ),
    ]
}

#[cfg(test)]
mod tests;
