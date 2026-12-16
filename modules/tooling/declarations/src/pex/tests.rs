use folio_format_declarations::MemberKind;
use folio_format_pex::{PexHeader, PexParameter};

use super::*;

#[test]
fn native_no_result_signatures_retain_only_the_facts_present_in_pex() {
    let mut file = PexFile::new(PexHeader::skyrim(0, "Demo.psc", "", ""));
    let function = PexFunction {
        name: file.intern("Run").unwrap(),
        return_type_name: file.intern("NONE").unwrap(),
        documentation_string: file.intern("").unwrap(),
        user_flags: 0,
        is_global: false,
        is_native: true,
        parameters: vec![PexParameter {
            name: file.intern("source").unwrap(),
            type_name: file.intern("Quest").unwrap(),
        }],
        locals: vec![],
        instructions: vec![],
    };
    let api = callable(&file, &function);
    assert_eq!(api.kind(), MemberKind::UnknownCallable);
    assert!(api.is_native());
    assert_eq!(api.ty(), None);
    assert_eq!(api.parameters()[0].default, ParameterDefault::Unknown);
}
