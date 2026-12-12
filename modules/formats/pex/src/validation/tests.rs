use super::*;
use crate::{PexOpcode, PexParameter, PexReadError};

/// Hand-assembled PEX: one Test.Run function, with a Return None instruction.
/// Debug records are independent of the production writer.
fn carrier(lines: &[u16], function: u16) -> Vec<u8> {
    let hex = "
        fa 57 c0 de 03 02 00 01 00 00 00 00 00 00 00 00
        00 00 00 00 00 00
        00 04
        00 00
        00 04 54 65 73 74
        00 04 4e 6f 6e 65
        00 03 52 75 6e
        01
        00 00 00 00 00 00 00 00
        00 01
        00 01 00 00
    ";
    let mut bytes = hex
        .split_whitespace()
        .map(|part| u8::from_str_radix(part, 16).unwrap())
        .collect::<Vec<_>>();
    bytes.extend_from_slice(&function.to_be_bytes());
    bytes.push(0); // Normal function, not a property accessor.
    bytes.extend_from_slice(
        &u16::try_from(lines.len())
            .expect("fixture line map fits u16")
            .to_be_bytes(),
    );
    for line in lines {
        bytes.extend_from_slice(&line.to_be_bytes());
    }
    let body = "
        00 00 00 01
        00 01 00 00 00 27
        00 00 00 00 00 00 00 00 00 00
        00 00 00 00 00 01
        00 00 00 01
        00 03 00 02 00 00 00 00 00 00 00
        00 00 00 00 00 01
        1a 00
    ";
    bytes.extend(
        body.split_whitespace()
            .map(|part| u8::from_str_radix(part, 16).unwrap()),
    );
    bytes
}

#[test]
fn empty_or_complete_line_maps_preserve_code_and_debug_records() {
    for lines in [vec![], vec![17]] {
        let bytes = carrier(&lines, 3);
        let file = PexFile::read_from_slice(&bytes).unwrap();
        assert_eq!(
            file.debug_info.as_ref().unwrap().functions[0].instruction_line_map,
            lines
        );
        let instructions = &file.objects[0].states[0].functions[0].instructions;
        assert_eq!(instructions.len(), 1);
        assert_eq!(instructions[0].opcode, PexOpcode::Return);
        assert_eq!(instructions[0].arguments, [PexValue::None]);
        assert_eq!(file.write_to_vec().unwrap(), bytes);
    }
}

#[test]
fn empty_line_maps_can_describe_multiple_instructions() {
    let mut file = PexFile::read_from_slice(&carrier(&[], 3)).unwrap();
    file.objects[0].states[0].functions[0]
        .instructions
        .insert(0, PexInstruction::new(PexOpcode::Nop, vec![]).unwrap());
    let decoded = PexFile::read_from_slice(&file.write_to_vec().unwrap()).unwrap();
    assert_eq!(
        decoded.objects[0].states[0].functions[0].instructions.len(),
        2
    );
    assert_eq!(
        decoded.debug_info.unwrap().functions[0].instruction_line_map,
        [] as [u16; 0]
    );
}

#[test]
fn nonempty_line_maps_still_require_one_entry_per_instruction() {
    assert!(matches!(
        PexFile::read_from_slice(&carrier(&[17, 18], 3)),
        Err(PexReadError::InvalidStructure { .. })
    ));
    let mut file = PexFile::read_from_slice(&carrier(&[17], 3)).unwrap();
    file.objects[0].states[0].functions[0]
        .instructions
        .insert(0, PexInstruction::new(PexOpcode::Nop, vec![]).unwrap());
    assert!(matches!(
        file.write_to_vec(),
        Err(PexWriteError::DebugLineMapLengthMismatch {
            expected: 2,
            actual: 1,
            ..
        })
    ));
}

#[test]
fn empty_line_maps_do_not_bypass_function_or_instruction_validation() {
    // Valid string IDs that do not name a function remain invalid debug references.
    for name in [0, 1, 2] {
        assert!(matches!(
            PexFile::read_from_slice(&carrier(&[], name)),
            Err(PexReadError::InvalidStructure { .. })
        ));
    }
    let mut bytes = carrier(&[], 3);
    bytes.pop(); // Truncate Return's operand.
    assert!(matches!(
        PexFile::read_from_slice(&bytes),
        Err(PexReadError::Truncated { .. })
    ));
    let mut file = PexFile::read_from_slice(&carrier(&[], 3)).unwrap();
    file.objects[0].states[0].functions[0].instructions[0]
        .arguments
        .clear();
    assert!(matches!(
        file.write_to_vec(),
        Err(PexWriteError::InvalidInstructionArity { .. })
    ));
}

#[test]
fn pex_preserves_calls_larger_than_the_packed_vm_count() {
    let mut file = PexFile::read_from_slice(&carrier(&[], 3)).unwrap();
    let method = file.intern("Handle").unwrap();
    let call = PexInstruction::new_variadic(
        PexOpcode::CallParent,
        vec![PexValue::Identifier(method), PexValue::None],
        vec![PexValue::Integer(1); 512],
    )
    .unwrap();
    file.objects[0].states[0].functions[0]
        .instructions
        .insert(0, call);

    let decoded = PexFile::read_from_slice(&file.write_to_vec().unwrap()).unwrap();
    let instructions = &decoded.objects[0].states[0].functions[0].instructions;
    assert_eq!(instructions[0].variadic_arguments.len(), 512);
    assert_eq!(instructions[1].opcode, PexOpcode::Return);
}

#[test]
fn property_accessors_compare_type_spellings_ignoring_ascii_case() {
    let mut file = PexFile::default();
    let property_name = file.intern("Items").unwrap();
    let empty = file.intern("").unwrap();
    let declared = file.intern("Example[]").unwrap();
    let getter_type = file.intern("example[]").unwrap();
    let setter_type = file.intern("EXAMPLE[]").unwrap();
    let none = file.intern("nOnE").unwrap();
    let other = file.intern("Other[]").unwrap();
    let getter = PexFunction {
        name: property_name,
        return_type_name: getter_type,
        documentation_string: empty,
        user_flags: 0,
        is_global: false,
        is_native: false,
        parameters: vec![],
        locals: vec![],
        instructions: vec![],
    };
    let mut property = PexProperty {
        name: property_name,
        type_name: declared,
        documentation_string: empty,
        user_flags: 0,
        is_readable: true,
        is_writable: true,
        is_auto: false,
        auto_var: None,
        write_function: Some(PexFunction {
            return_type_name: none,
            parameters: vec![PexParameter {
                name: file.intern("values").unwrap(),
                type_name: setter_type,
            }],
            ..getter.clone()
        }),
        read_function: Some(getter),
    };
    let check = |property: &PexProperty| {
        validate_property_for_write(property, file.strings.len(), &file.strings)
    };
    check(&property).unwrap();

    property.read_function.as_mut().unwrap().return_type_name = other;
    assert!(matches!(
        check(&property),
        Err(PexWriteError::InvalidAccessorSignature {
            accessor: "getter",
            ..
        })
    ));
    property.read_function.as_mut().unwrap().return_type_name = getter_type;
    property.write_function.as_mut().unwrap().parameters[0].type_name = other;
    assert!(matches!(
        check(&property),
        Err(PexWriteError::InvalidAccessorSignature {
            accessor: "setter",
            ..
        })
    ));
    property.write_function.as_mut().unwrap().parameters[0].type_name = setter_type;
    property.write_function.as_mut().unwrap().return_type_name = other;
    assert!(matches!(
        check(&property),
        Err(PexWriteError::InvalidAccessorSignature {
            accessor: "setter",
            ..
        })
    ));
}
