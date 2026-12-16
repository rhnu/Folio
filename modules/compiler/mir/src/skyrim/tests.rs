use folio_source::{FileId, TextRange};

use super::*;

#[test]
fn callbacks_observe_the_state_on_the_correct_side_of_the_assignment() {
    let source = SourceSpan {
        file: FileId(1),
        range: TextRange { start: 10, end: 20 },
    };
    let [get, goto] = state_methods(source);
    assert_eq!(
        get.blocks[0].terminator,
        Terminator::Return(Value::Slot(SlotId::State))
    );
    let block = &goto.blocks[0];
    let [exit, update, entry] = &block.instructions[..] else {
        panic!("expected two callbacks and a state write")
    };
    let callback = |operation: &Op, expected: &str| {
        matches!(operation,
        Op::CallMethod {name,receiver:Value::Slot(SlotId::SelfRef),args,..}
        if name.eq_ignore_ascii_case(expected) && args.is_empty())
    };
    assert!(callback(&exit.op, "OnEndState"));
    assert_eq!(
        update.op,
        Op::Assign(SlotId::State, Value::Slot(SlotId::Parameter(0)))
    );
    assert!(callback(&entry.op, "OnBeginState"));
    assert_eq!(block.terminator, Terminator::Return(Value::None));
}
