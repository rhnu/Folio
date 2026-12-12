use super::analyze_sources;

#[test]
fn array_length_can_be_read_but_cannot_be_assigned() {
    let source = "ScriptName Lengths
Int Property Size Auto
Function Run(Int[] values)
 Int count = values.Length
 Self.Size = count
 Self.Size += count
 values[0] = count
 values.Length = count
 values.lEnGtH += count
EndFunction\n";
    let (diagnostics, _) = analyze_sources(&[source]);
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    for (diagnostic, target) in diagnostics.iter().zip(["values.Length", "values.lEnGtH"]) {
        assert_eq!(diagnostic.code, "semantic.not-assignable");
        let range = diagnostic
            .primary
            .expect("assignment target location")
            .range;
        assert_eq!(&source[range.start..range.end], target);
    }
}
