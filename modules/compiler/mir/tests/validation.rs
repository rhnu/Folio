//! Public validation of complete scripts, properties, and inherited storage.
#[path = "common/support.rs"]
mod common;
use common::{function, script, source};
use folio_mir::{
    BasicBlock, ExternalSlot, Function, FunctionOrigin, Instruction, Local, Op, Property, Script,
    SlotId, Terminator, Type, ValidationErrorKind, Value, state_methods, validate,
};

#[test]
fn validates_accessor_bodies_and_explicit_inherited_storage() {
    let mut getter = function(vec![]);
    getter.name = "Get".into();
    getter.return_type = Type::Int;
    getter.blocks[0].terminator = Terminator::Return(Value::Slot(SlotId::Inherited(0)));
    let mut script = script();
    script.external_slots.push(ExternalSlot {
        owner: "Base".into(),
        name: "inherited".into(),
        ty: Type::Int,
    });
    script.properties.push(Property {
        name: "Value".into(),
        ty: Type::Int,
        auto_var: None,
        getter: Some(getter),
        setter: None,
        read_only: true,
        flags: 0,
        source: source(),
    });
    assert!(validate(&script).is_ok());
    script.external_slots.clear();
    assert!(
        validate(&script)
            .unwrap_err()
            .iter()
            .any(|error| error.kind == ValidationErrorKind::UnknownSlot(SlotId::Inherited(0)))
    );
}
