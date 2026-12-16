use super::*;

#[test]
fn integrity_covers_both_input_identity_and_result() {
    let original = checksum("first", b"result");
    assert_ne!(original, checksum("first", b"resulT"));
    assert_ne!(original, checksum("second", b"result"));
}
