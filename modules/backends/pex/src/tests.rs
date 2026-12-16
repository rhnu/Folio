use folio_mir::{BasicBlock, BlockId, Instruction, Local, Property, Terminator, Type, Variable};
use folio_profiles::TargetProfile;
use folio_source::TextRange;

use super::*;

fn source() -> SourceSpan {
    SourceSpan {
        file: FileId(1),
        range: TextRange { start: 0, end: 0 },
    }
}

fn script() -> Script {
    Script {
        target: TargetProfile::skyrim_se(),
        name: "Example".into(),
        parent: String::new(),
        flags: 0,
        flag_table: vec![("Hidden".into(), 0), ("Conditional".into(), 1)],
        auto_state: String::new(),
        variables: vec![],
        external_slots: vec![],
        properties: vec![],
        functions: Vec::from(folio_mir::state_methods(TargetAbi::SkyrimSe, source())),
        state_names: vec![],
        source: source(),
        decisions: vec![],
    }
}

fn getter(value: Value) -> Function {
    Function {
        name: "Get".into(),
        state: String::new(),
        return_type: Type::Int,
        parameters: vec![],
        locals: vec![],
        blocks: vec![BasicBlock {
            instructions: vec![],
            terminator: Terminator::Return(value),
            source: source(),
        }],
        origin: FunctionOrigin::Source,
        flags: 0,
        is_global: false,
        is_native: false,
        is_event: false,
        source: source(),
    }
}

fn decoded(script: &Script) -> PexFile {
    PexFile::read_from_slice(&emit(script, &EmissionOptions::default()).unwrap()).unwrap()
}

#[test]
fn skyrim_se_emits_the_skyrim_layout_at_version_3_2() {
    use folio_format_pex::PexVersion;
    let output = decoded(&script());
    let header = output.header();
    assert_eq!(header.target(), PexTarget::Skyrim);
    assert_eq!(header.pex_version(), PexVersion::new(3, 2));
    assert!(header.target().supports_pex_version(PexVersion::new(3, 1)));
}

#[test]
fn signed_mask_values_survive_pex_encoding() {
    for value in [i32::MIN, -1] {
        let mut input = script();
        input.functions.push(getter(Value::Int(value)));
        let output = decoded(&input);
        let function = output.objects[0]
            .states
            .iter()
            .flat_map(|state| &state.functions)
            .find(|function| output.resolve_string(function.name) == Some("Get"))
            .expect("emitted function");
        let instruction = &function.instructions[0];
        assert_eq!(instruction.opcode, PexOpcode::Return);
        assert_eq!(instruction.arguments, [PexValue::Integer(value)]);
    }
}

#[test]
fn literal_getter_serializes_without_an_auto_or_saved_variable() {
    let mut input = script();
    input.properties.push(Property {
        name: "Answer".into(),
        ty: Type::Int,
        auto_var: None,
        read_only: true,
        getter: Some(getter(Value::Int(42))),
        setter: None,
        flags: 0,
        source: source(),
    });
    let output = decoded(&input);
    let object = &output.objects[0];
    assert_eq!(object.variables, [] as [folio_format_pex::PexVariable; 0]);
    let property = &object.properties[0];
    assert!(property.is_readable);
    assert!(!property.is_writable);
    assert!(!property.is_auto);
    assert!(property.auto_var.is_none());
    let instructions = &property.read_function.as_ref().unwrap().instructions;
    assert_eq!(instructions.len(), 1);
    assert_eq!(instructions[0].opcode, PexOpcode::Return);
    assert_eq!(instructions[0].arguments, vec![PexValue::Integer(42)]);
}

#[test]
fn conditional_is_serialized_on_auto_storage_separately_from_property_metadata() {
    let mut input = script();
    input.variables.push(Variable {
        name: "::Answer_var".into(),
        ty: Type::Int,
        initial: Value::Int(42),
        flags: 2,
        source: source(),
    });
    input.properties.push(Property {
        name: "Answer".into(),
        ty: Type::Int,
        auto_var: Some(SlotId::Field(0)),
        read_only: false,
        getter: None,
        setter: None,
        flags: 1,
        source: source(),
    });
    let output = decoded(&input);
    assert_eq!(output.objects[0].variables[0].user_flags, 2);
    assert_eq!(output.objects[0].properties[0].user_flags, 1);
}

#[test]
fn generated_methods_keep_documentation_and_callbacks_without_source_debug_records() {
    let options = EmissionOptions {
        debug_info: true,
        ..EmissionOptions::default()
    };
    let output = PexFile::read_from_slice(&emit(&script(), &options).unwrap()).unwrap();
    assert_eq!(
        output.debug_info.as_ref().unwrap().functions,
        [] as [PexDebugFunctionInfo; 0]
    );
    let methods = &output.objects[0].states[0].functions;
    assert_eq!(methods.len(), 2);
    assert_eq!(
        output.resolve_string(methods[0].documentation_string),
        Some("Function that returns the current state")
    );
    assert_eq!(
        output.resolve_string(methods[1].documentation_string),
        Some("Function that switches this object to the specified state")
    );
    let function = output.objects[0].states[0]
        .functions
        .iter()
        .find(|function| output.string_table()[function.name.index() as usize] == "GotoState")
        .unwrap();
    assert_eq!(
        output.string_table()[function.parameters[0].name.index() as usize],
        "asNewState"
    );
    let instructions = &function.instructions;
    assert_eq!(instructions.len(), 4);
    assert_eq!(instructions[0].opcode, PexOpcode::CallMethod);
    assert_eq!(instructions[1].opcode, PexOpcode::Assign);
    assert_eq!(instructions[2].opcode, PexOpcode::CallMethod);
    assert_eq!(instructions[3].opcode, PexOpcode::Return);
    for (index, expected) in [(0, "onEndState"), (2, "onBeginState")] {
        let PexValue::Identifier(name) = instructions[index].arguments[0] else {
            panic!("callback must have a method name")
        };
        assert_eq!(output.string_table()[name.index() as usize], expected);
    }
    assert_eq!(instructions[3].arguments, vec![PexValue::None]);
}

#[test]
fn emission_rejects_local_state_overflow_before_encoding() {
    let mut input = script();
    input.state_names = (0..127).map(|index| format!("S{index}")).collect();
    assert_eq!(decoded(&input).objects[0].states.len(), 128);
    input.state_names.push("TooMany".into());
    assert!(
        emit(&input, &EmissionOptions::default())
            .unwrap_err()
            .iter()
            .any(|error| error.code == "pex.mir")
    );
}

#[test]
fn relative_transfers_and_debug_lines_follow_emitted_program_counters() {
    let at = |line: usize| SourceSpan {
        range: TextRange {
            start: line * 2,
            end: line * 2 + 1,
        },
        ..source()
    };
    let block = |line, terminator| BasicBlock {
        instructions: vec![],
        terminator,
        source: at(line),
    };
    let branch = |when_true, when_false| Terminator::Branch {
        condition: Value::Bool(true),
        when_true: BlockId(when_true),
        when_false: BlockId(when_false),
    };
    let mut input = script();
    let mut function = getter(Value::Int(0));
    function.locals.push(Local {
        name: "count".into(),
        ty: Type::Int,
    });
    function.blocks = vec![
        block(0, Terminator::Goto(BlockId(1))),
        block(1, branch(2, 4)),
        block(2, branch(0, 3)),
        block(3, branch(1, 6)),
        block(4, Terminator::Goto(BlockId(5))),
        block(5, Terminator::Goto(BlockId(2))),
        block(6, Terminator::Return(Value::Slot(SlotId::Local(0)))),
    ];
    function.blocks[1].instructions.push(Instruction {
        op: Op::Assign(SlotId::Local(0), Value::Int(3)),
        source: at(0),
    });
    input.functions.push(function);
    let options = EmissionOptions {
        debug_info: true,
        source_text: BTreeMap::from([(FileId(1), "a\nb\nc\nd\ne\nf\ng\n".into())]),
        ..EmissionOptions::default()
    };
    let mut emitter = Emitter::new(&input, &options);
    let object = emitter.object().unwrap();
    let run = object.states[0].functions.last().unwrap();
    let code = &run.instructions;
    assert_eq!(code.len(), 7);
    assert_eq!(code[0].opcode, PexOpcode::Assign);
    assert_eq!(code[6].opcode, PexOpcode::Return);
    assert_eq!(code[0].arguments[0], code[6].arguments[0]);
    for (pc, opcode, delta) in [
        (1, PexOpcode::JmpF, 4),
        (2, PexOpcode::JmpT, -2),
        (3, PexOpcode::JmpT, -3),
        (4, PexOpcode::Jmp, 2),
        (5, PexOpcode::Jmp, -3),
    ] {
        assert_eq!(code[pc].opcode, opcode);
        assert_eq!(code[pc].arguments.last(), Some(&PexValue::Integer(delta)));
    }
    let debug = emitter.debug_functions;
    assert_eq!(debug.len(), 1);
    assert_eq!(debug[0].function_name, run.name);
    assert_eq!(debug[0].instruction_line_map, [1, 2, 3, 4, 4, 6, 7]);
}

#[test]
fn inherited_fields_use_the_parent_slot_without_creating_local_storage() {
    let mut input = script();
    input.parent = "Base".into();
    input.external_slots.push(folio_mir::ExternalSlot {
        owner: "Base".into(),
        name: "::Count_var".into(),
        ty: Type::Int,
    });
    input
        .functions
        .push(getter(Value::Slot(SlotId::Inherited(0))));
    let options = EmissionOptions::default();
    let mut emitter = Emitter::new(&input, &options);
    let object = emitter.object().unwrap();
    assert_eq!(object.variables, [] as [PexVariable; 0]);
    let method = object.states[0].functions.last().unwrap();
    let PexValue::Identifier(id) = method.instructions[0].arguments[0] else {
        panic!("expected inherited field reference")
    };
    assert_eq!(emitter.file.resolve_string(id), Some("::Count_var"));
}
