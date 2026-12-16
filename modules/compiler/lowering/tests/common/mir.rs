//! Look up fixture functions independently of generated runtime methods.
use folio_mir::{Function, FunctionOrigin, Op, Script};

pub(super) fn source_function<'a>(script: &'a Script, name: &str) -> &'a Function {
    script
        .functions
        .iter()
        .find(|function| {
            function.origin == FunctionOrigin::Source
                && function.state.is_empty()
                && function.name == name
        })
        .unwrap_or_else(|| panic!("missing source function {name}"))
}

/// Inspect operations across all blocks when the order of blocks is irrelevant.
pub(super) fn operations(function: &Function) -> impl Iterator<Item = &Op> {
    function
        .blocks
        .iter()
        .flat_map(|block| block.instructions.iter().map(|instruction| &instruction.op))
}
