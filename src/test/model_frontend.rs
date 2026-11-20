use crate::model::frontend_model::*;
use ironcalc_base::UserModel;

/// Helper: create a minimal empty workbook model for testing.
#[allow(clippy::expect_used)]
fn make_model() -> UserModel<'static> {
    UserModel::new_empty("Sheet1", "en", "UTC", "en").expect("failed to create test model")
}

#[test]
fn toolbar_state_reflects_active_cell() {
    let m = make_model();
    let ts = m.toolbar_state();
    assert!(!ts.format.bold);
    assert!(!ts.format.italic);
    assert!(ts.style.font_size > 0.0);
}

#[test]
fn sheet_dimension_empty_sheet() {
    let m = make_model();
    let d = m.sheet_dimension();
    // Empty sheet defaults to (1,1,1,1).
    assert_eq!(d.r1, 1);
    assert_eq!(d.c1, 1);
    assert_eq!(d.r2, 1);
    assert_eq!(d.c2, 1);
}

#[allow(clippy::unwrap_used)]
#[test]
fn sheet_dimension_after_input() {
    let mut m = make_model();
    m.set_user_input(0, 5, 3, "hello").unwrap();
    m.evaluate();
    let d = m.sheet_dimension();
    assert!(d.r2 >= 5);
    assert!(d.c2 >= 3);
}
