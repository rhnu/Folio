use folio_mir::BlockId;
use folio_source::{FileId, SourceSpan, TextRange};

use super::branch_offset;

fn source() -> SourceSpan {
    SourceSpan {
        file: FileId(7),
        range: TextRange { start: 3, end: 5 },
    }
}

#[test]
fn relative_branches_preserve_direction_and_signed_boundaries() {
    let maximum = usize::try_from(i32::MAX).expect("i32 maximum fits usize");
    let starts = [7, maximum, 0];
    for (current, target, expected) in [
        (2, 0, 5),
        (10, 0, -3),
        (0, 1, i32::MAX),
        (maximum + 1, 2, i32::MIN),
    ] {
        assert_eq!(
            branch_offset(&starts, current, BlockId(target), source()),
            Ok(expected)
        );
    }
}

#[test]
fn invalid_branches_retain_the_responsible_source_location() {
    let maximum = usize::try_from(i32::MAX).expect("i32 maximum fits usize");
    let starts = [maximum + 1, 0];
    for (current, target) in [(0, 0), (maximum + 2, 1), (0, 9)] {
        let diagnostic = branch_offset(&starts, current, BlockId(target), source())
            .expect_err("invalid branch must fail");
        assert_eq!(diagnostic.code, "pex.branch");
        assert_eq!(diagnostic.primary, Some(source()));
    }
}
