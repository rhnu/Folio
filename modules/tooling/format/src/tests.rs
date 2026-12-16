use super::*;

#[test]
fn preserves_interiors_of_continuations_and_multiline_comments() {
    let source = "Scriptname Example\r\nFunction Run()\r\n;/ one\r\n\r\n   two /;\r\nInt x=1\\ ; sum\r\n       + 2\r\nx=x+1\r\nEndFunction";
    let formatted = format_source(source, PapyrusDialect::Skyrim).unwrap();
    assert!(formatted.contains(";/ one\r\n\r\n   two /;\r\n"));
    assert!(formatted.contains("    Int x = 1 \\ ; sum\r\n       + 2\r\n"));
    assert!(formatted.ends_with("    x = x + 1\r\nEndFunction\r\n"));
    assert_eq!(
        format_source(&formatted, PapyrusDialect::Skyrim).unwrap(),
        formatted
    );
}

#[test]
fn block_terminators_align_without_stealing_control_statement_indentation() {
    let source = "Scriptname Example\nState Open\nInt Function Read(Int x)\nIf(x>0)\nReturn(x)\nEndIf\nReturn 0\nEndFunction\nEndState\n";
    let formatted = format_source(source, PapyrusDialect::Skyrim).unwrap();
    assert!(formatted.contains("        If (x > 0)\n            Return (x)\n        EndIf\n"));
    assert!(formatted.ends_with("    EndFunction\nEndState\n"));
}
