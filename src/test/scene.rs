use crate::coord::CellArea;
use crate::scene::clipboard_range_on_sheet;

#[test]
fn clipboard_overlay_only_matches_its_source_sheet() {
    let range = CellArea {
        r1: 2,
        c1: 3,
        r2: 5,
        c2: 7,
    };

    assert_eq!(clipboard_range_on_sheet(1, range, 1), Some(range.into()));
    assert_eq!(clipboard_range_on_sheet(1, range, 0), None);
}
