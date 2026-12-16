//! Minimal source-mapped MIR builders shared by validation tests.
use folio_profiles::TargetProfile;
use folio_source::{FileId, SourceSpan, TextRange};

use crate::{
    BasicBlock, Function, FunctionOrigin, Instruction, Local, Op, Script, Terminator, Type, Value,
    state_methods,
};

pub(crate) fn source() -> SourceSpan {
    SourceSpan {
        file: FileId(7),
        range: TextRange { start: 10, end: 20 },
    }
}

pub(crate) fn script() -> Script {
    Script {
        target: TargetProfile::skyrim_se(),
        name: "Child".into(),
        parent: "Base".into(),
        flags: 0,
        flag_table: vec![],
        auto_state: String::new(),
        variables: vec![],
        external_slots: vec![],
        properties: vec![],
        functions: state_methods(folio_profiles::TargetAbi::SkyrimSe, source()).into(),
        state_names: vec![],
        source: source(),
        decisions: vec![],
    }
}

pub(crate) fn block(ops: Vec<Op>, terminator: Terminator) -> BasicBlock {
    BasicBlock {
        instructions: ops
            .into_iter()
            .map(|op| Instruction {
                op,
                source: source(),
            })
            .collect(),
        terminator,
        source: source(),
    }
}

pub(crate) fn function(ops: Vec<Op>) -> Function {
    Function {
        name: "Evaluate".into(),
        state: String::new(),
        return_type: Type::None,
        parameters: vec![],
        locals: vec![Local {
            name: "result".into(),
            ty: Type::Int,
        }],
        blocks: vec![block(ops, Terminator::Return(Value::None))],
        origin: FunctionOrigin::Source,
        is_global: false,
        is_native: false,
        is_event: false,
        flags: 0,
        source: source(),
    }
}
