use std::cell::RefCell;
use std::rc::Rc;

use crate::components::workbook::worksheet::Worksheet;
use crate::coord::CellAddress;
use crate::events::{EventBus, FormatEvent, SpreadsheetEvent, StructureEvent};
use crate::input::mouse::{CanvasHandle, with_canvas};
use crate::input::{nav::run_grid_command, sheet::select_sheet};
use crate::model::AppClipboard;
use crate::state::{ModelStore, WorkbookState};
use iron_canvas_core::CellCoord;
use iron_canvas_navigation::{GridCommand, SelectionReveal};
use ironcalc_base::UserModel;
use leptos::mount::{UnmountHandle, mount_to};
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

struct MountedWorksheet {
    model: ModelStore,
    state: WorkbookState,
    canvas: CanvasHandle,
    _unmount: Box<dyn std::any::Any>,
}

fn empty_model() -> UserModel<'static> {
    UserModel::new_empty("Sheet1", "en", "UTC", "en").expect("create test workbook")
}

fn mount_worksheet(model: UserModel<'static>) -> MountedWorksheet {
    let document = window().document().expect("document");
    let host = document
        .create_element("div")
        .expect("host element")
        .dyn_into::<web_sys::HtmlElement>()
        .expect("host div");
    document
        .body()
        .expect("document body")
        .append_child(&host)
        .expect("attach host");

    let captured = Rc::new(RefCell::new(None));
    let captured_for_mount = Rc::clone(&captured);
    let unmount: UnmountHandle<_> = mount_to(host, move || {
        let state = WorkbookState::new(EventBus::new());
        let model = StoredValue::new_local(model);
        let canvas = state.canvas_handle;
        let clipboard: StoredValue<Option<AppClipboard>, LocalStorage> =
            StoredValue::new_local(None);

        provide_context(state);
        provide_context(model);
        provide_context(canvas);
        provide_context(clipboard);
        *captured_for_mount.borrow_mut() = Some((model, state, canvas));

        view! { <Worksheet /> }
    });
    let (model, state, canvas) = captured.borrow_mut().take().expect("worksheet context");

    MountedWorksheet {
        model,
        state,
        canvas,
        _unmount: Box::new(unmount),
    }
}

async fn next_frame() {
    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        let win = window();
        let _ = win.request_animation_frame(&resolve);
    });
    let _ = wasm_bindgen_futures::JsFuture::from(promise).await;
}

async fn wait_for_frame(fixture: &MountedWorksheet, sheet: u32, workbook_id: u64) {
    for _ in 0..6 {
        next_frame().await;
        let ready = fixture.canvas.with_value(|slot| {
            slot.as_ref()
                .is_some_and(|scene| scene.matches_context(sheet, workbook_id))
        });
        if ready {
            return;
        }
    }
    panic!("worksheet frame did not commit for sheet {sheet}, workbook {workbook_id}");
}

async fn wait_for_commit(fixture: &MountedWorksheet, previous: u64) {
    for _ in 0..6 {
        next_frame().await;
        if fixture.state.committed_frame.get_untracked() != previous {
            return;
        }
    }
    panic!("worksheet did not commit after the model event");
}

#[wasm_bindgen_test]
async fn worksheet_scrolls_without_changing_selection() {
    let fixture = mount_worksheet(empty_model());
    wait_for_frame(&fixture, 0, 0).await;

    let previous_commit = fixture.state.committed_frame.get_untracked();
    let selection = fixture.model.with_value(|model| model.get_selected_cell());
    let moved = run_grid_command(
        fixture.model,
        &fixture.state,
        GridCommand::Scroll {
            dx: 100.0,
            dy: 610.0,
        },
        false,
    )
    .expect("scroll command");
    assert!(moved);
    wait_for_commit(&fixture, previous_commit).await;
    fixture.model.with_value(|model| {
        let view = model.get_selected_view();
        assert!(view.top_row > 1 && view.left_column > 1);
        assert_eq!(model.get_selected_cell(), selection);
    });
}

#[wasm_bindgen_test]
async fn worksheet_ignores_geometry_from_the_previous_sheet() {
    let fixture = mount_worksheet(empty_model());
    wait_for_frame(&fixture, 0, 0).await;
    assert!(with_canvas(fixture.canvas, fixture.model, fixture.state, |_| ()).is_some());

    fixture.model.update_value(|model| {
        model.new_sheet().expect("add second sheet");
    });
    fixture.state.emit_event(SpreadsheetEvent::Structure(
        StructureEvent::WorksheetAdded {
            sheet: 1,
            name: "Sheet2".to_string(),
        },
    ));

    assert!(with_canvas(fixture.canvas, fixture.model, fixture.state, |_| ()).is_none());
    wait_for_frame(&fixture, 1, 0).await;
    assert!(with_canvas(fixture.canvas, fixture.model, fixture.state, |_| ()).is_some());
}

#[wasm_bindgen_test]
async fn worksheet_reveals_a_cell_before_the_first_frame_of_a_new_sheet() {
    let mut model = empty_model();
    model.new_sheet().expect("add second sheet");
    model.set_selected_sheet(0).expect("select first sheet");
    let fixture = mount_worksheet(model);
    wait_for_frame(&fixture, 0, 0).await;

    select_sheet(1, fixture.model, &fixture.state).expect("select second sheet");
    let target = CellCoord { row: 100, col: 1 };
    let moved = run_grid_command(
        fixture.model,
        &fixture.state,
        GridCommand::Select {
            anchor: target,
            focus: target,
            reveal: SelectionReveal::RevealFocus,
        },
        false,
    )
    .expect("reveal on newly selected sheet");
    assert!(moved);
    assert!(
        fixture
            .model
            .with_value(|model| model.get_selected_view().top_row)
            > 1
    );

    wait_for_frame(&fixture, 1, 0).await;
    assert!(
        with_canvas(fixture.canvas, fixture.model, fixture.state, |scene| {
            scene.cell_rect(100, 1).is_some()
        })
        .unwrap_or(false)
    );
}

#[wasm_bindgen_test]
async fn worksheet_preserves_pixel_offsets_when_switching_tabs() {
    let mut model = empty_model();
    model.new_sheet().expect("add second sheet");
    model.set_selected_sheet(0).expect("select first sheet");
    let fixture = mount_worksheet(model);
    wait_for_frame(&fixture, 0, 0).await;

    let moved = run_grid_command(
        fixture.model,
        &fixture.state,
        GridCommand::Scroll { dx: 7.0, dy: 9.0 },
        false,
    )
    .expect("scroll by a partial cell");
    assert!(moved);
    let position = crate::input::nav::frame_view(fixture.model, &fixture.state)
        .expect("view")
        .1;
    assert_eq!((position.offset_x, position.offset_y), (7, 9));

    select_sheet(1, fixture.model, &fixture.state).expect("select second sheet");
    wait_for_frame(&fixture, 1, 0).await;
    select_sheet(0, fixture.model, &fixture.state).expect("restore first sheet");
    wait_for_frame(&fixture, 0, 0).await;

    let restored = crate::input::nav::frame_view(fixture.model, &fixture.state)
        .expect("restored view")
        .1;
    assert_eq!(restored, position);
}

#[wasm_bindgen_test]
async fn worksheet_ignores_geometry_from_the_previous_workbook() {
    let fixture = mount_worksheet(empty_model());
    wait_for_frame(&fixture, 0, 0).await;

    let previous_commit = fixture.state.committed_frame.get_untracked();
    fixture.model.update_value(|model| *model = empty_model());
    fixture.state.advance_workbook_generation();
    fixture
        .state
        .emit_event(SpreadsheetEvent::Structure(StructureEvent::DocumentReset));

    assert!(with_canvas(fixture.canvas, fixture.model, fixture.state, |_| ()).is_none());
    wait_for_commit(&fixture, previous_commit).await;
    wait_for_frame(&fixture, 0, 1).await;
    assert!(with_canvas(fixture.canvas, fixture.model, fixture.state, |_| ()).is_some());
}

#[wasm_bindgen_test]
async fn worksheet_refreshes_selection_after_hiding_a_sheet() {
    let mut model = empty_model();
    model
        .set_selected_cell(5, 2)
        .expect("select B5 on the first sheet");
    model.new_sheet().expect("add second sheet");
    model
        .set_selected_cell(1, 1)
        .expect("select A1 on the second sheet");

    let fixture = mount_worksheet(model);
    wait_for_frame(&fixture, 1, 0).await;

    let previous_commit = fixture.state.committed_frame.get_untracked();
    fixture
        .state
        .emit_event(SpreadsheetEvent::Format(FormatEvent::CellStyleChanged {
            address: CellAddress {
                sheet: 1,
                row: 1,
                column: 1,
            },
        }));
    wait_for_commit(&fixture, previous_commit).await;
    assert!(
        fixture
            .state
            .events
            .navigation
            .with_untracked(Vec::is_empty),
        "format change leaves navigation events empty"
    );

    let previous_commit = fixture.state.committed_frame.get_untracked();
    fixture.model.update_value(|model| {
        model.hide_sheet(1).expect("hide selected sheet");
    });
    fixture.state.emit_event(SpreadsheetEvent::Structure(
        StructureEvent::WorksheetHidden { sheet: 1 },
    ));
    wait_for_commit(&fixture, previous_commit).await;

    assert_eq!(
        fixture
            .state
            .overlays
            .get_untracked()
            .selection_snapshot
            .map(|snapshot| snapshot.active_cell()),
        Some(iron_canvas_core::CellCoord { row: 5, col: 2 })
    );
}

#[wasm_bindgen_test]
async fn cf_marks_preserve_revision_selection_and_content_event_reuse() {
    use crate::components::panels::conditional_formatting::{
        commands::SourceSnapshot, inspection::CfInspection, lifecycle::DraftOwner,
        ranges::parse_ranges,
    };
    use crate::state::{ActiveDrawer, RangeCaptureTarget};
    use ironcalc_base::{cf_types::CfRuleInput, types::Dxf};
    let mut model = empty_model();
    model
        .add_conditional_formatting(
            0,
            "A1:B3 D4:E6",
            CfRuleInput::Blanks {
                format: Dxf::default(),
                stop_if_true: false,
            },
        )
        .expect("add two-area CF rule");
    let fixture = mount_worksheet(model);
    wait_for_frame(&fixture, 0, 0).await;
    fixture.state.emit_event(SpreadsheetEvent::Format(
        FormatEvent::ConditionalFormattingChanged { sheet: 0 },
    ));
    let previous = fixture.state.committed_frame.get_untracked();
    wait_for_commit(&fixture, previous).await;
    let revision = fixture.state.render_revision.get_untracked();
    let before = fixture.model.with_value(|model| model.to_bytes());
    let owner = DraftOwner {
        workbook: 0,
        structure: fixture.state.events.cf_structure_seq.get_value(),
        sheet: 0,
    };
    let inspection = CfInspection {
        owner,
        source: fixture
            .model
            .with_value(|model| SourceSnapshot::capture(model, 0))
            .expect("source rules"),
        index: 0,
        areas: parse_ranges("A1:B3 D4:E6").expect("two valid areas"),
    };
    let previous = fixture.state.committed_frame.get_untracked();
    fixture
        .state
        .active_drawer
        .set(Some(ActiveDrawer::ConditionalFormatting));
    fixture.state.cf_inspection.set(Some(inspection));
    wait_for_commit(&fixture, previous).await;
    assert_eq!(fixture.state.overlays.get_untracked().range_marks.len(), 2);
    assert_eq!(
        fixture.state.render_revision.get_untracked(),
        revision,
        "marks cannot replay the pending format event"
    );
    assert_eq!(fixture.model.with_value(|model| model.to_bytes()), before);
    let previous = fixture.state.committed_frame.get_untracked();
    fixture
        .state
        .range_capture
        .set(Some(RangeCaptureTarget::CfRange));
    wait_for_commit(&fixture, previous).await;
    assert!(
        fixture
            .state
            .overlays
            .get_untracked()
            .range_marks
            .is_empty()
    );
    let previous = fixture.state.committed_frame.get_untracked();
    fixture.state.range_capture.set(None);
    wait_for_commit(&fixture, previous).await;
    assert_eq!(fixture.state.overlays.get_untracked().range_marks.len(), 2);
    let previous = fixture.state.committed_frame.get_untracked();
    fixture.state.active_drawer.set(None);
    wait_for_commit(&fixture, previous).await;
    assert!(
        fixture
            .state
            .overlays
            .get_untracked()
            .range_marks
            .is_empty()
    );
    assert_eq!(fixture.state.render_revision.get_untracked(), revision);
}

#[wasm_bindgen_test]
async fn cf_invalid_draft_and_replacement_clear_marks_without_losing_saved_inspection() {
    use crate::components::panels::conditional_formatting::{
        commands::SourceSnapshot, inspection::CfInspection, lifecycle::DraftOwner,
        ranges::parse_ranges,
    };
    use crate::state::{ActiveDrawer, CfExit, CfRuleEditState};
    use ironcalc_base::{cf_types::CfRuleInput, types::Dxf};
    let rule = CfRuleInput::Blanks {
        format: Dxf::default(),
        stop_if_true: false,
    };
    let mut model = empty_model();
    model
        .add_conditional_formatting(0, "A1:B3 D4:E6", rule.clone())
        .expect("add CF rule");
    let fixture = mount_worksheet(model);
    wait_for_frame(&fixture, 0, 0).await;
    let owner = DraftOwner {
        workbook: 0,
        structure: 0,
        sheet: 0,
    };
    let source = fixture
        .model
        .with_value(|model| SourceSnapshot::capture(model, 0))
        .expect("source");
    fixture
        .state
        .active_drawer
        .set(Some(ActiveDrawer::ConditionalFormatting));
    fixture.state.cf_inspection.set(Some(CfInspection {
        owner,
        source: source.clone(),
        index: 0,
        areas: parse_ranges("A1:B3 D4:E6").expect("areas"),
    }));
    let previous = fixture.state.committed_frame.get_untracked();
    fixture.state.editing_cf_rule.set(Some(CfRuleEditState {
        owner,
        source,
        sheet: 0,
        index: Some(0),
        range: "A1:B3 D4:E6".into(),
        rule,
    }));
    wait_for_commit(&fixture, previous).await;
    let range_input = window()
        .document()
        .expect("worksheet document")
        .query_selector(".cfm-editor-form .rp-input")
        .expect("query draft range field")
        .expect("mounted draft range field")
        .dyn_into::<web_sys::HtmlInputElement>()
        .expect("range field is an input");
    let previous = fixture.state.committed_frame.get_untracked();
    range_input.set_value("F2:H4");
    range_input
        .dispatch_event(&web_sys::Event::new("input").expect("range input event"))
        .expect("update draft range");
    wait_for_commit(&fixture, previous).await;
    assert_eq!(fixture.state.overlays.get_untracked().range_marks.len(), 1);
    // A grid selection during editing keeps the draft preview and its saved rule.
    let previous = fixture.state.committed_frame.get_untracked();
    let cell = CellCoord { row: 2, col: 3 };
    run_grid_command(
        fixture.model,
        &fixture.state,
        GridCommand::Select {
            anchor: cell,
            focus: cell,
            reveal: SelectionReveal::PreserveViewport,
        },
        true,
    )
    .unwrap();
    wait_for_commit(&fixture, previous).await;
    assert_eq!(
        fixture.state.overlays.get_untracked().range_marks[0].range,
        crate::coord::CellArea {
            r1: 2,
            c1: 6,
            r2: 4,
            c2: 8
        }
        .into()
    );
    let previous = fixture.state.committed_frame.get_untracked();
    range_input.set_value("F2:H4 INVALID");
    range_input
        .dispatch_event(&web_sys::Event::new("input").expect("invalid range input event"))
        .expect("update invalid draft range");
    wait_for_commit(&fixture, previous).await;
    assert!(
        fixture
            .state
            .overlays
            .get_untracked()
            .range_marks
            .is_empty()
    );
    let previous = fixture.state.committed_frame.get_untracked();
    fixture.state.finish_cf_exit(CfExit::Manager);
    wait_for_commit(&fixture, previous).await;
    assert_eq!(fixture.state.overlays.get_untracked().range_marks.len(), 2);
    let previous = fixture.state.committed_frame.get_untracked();
    fixture.state.advance_workbook_generation();
    fixture.state.reset_view_state();
    fixture
        .state
        .emit_event(SpreadsheetEvent::Structure(StructureEvent::DocumentReset));
    wait_for_commit(&fixture, previous).await;
    assert!(fixture.state.cf_inspection.get_untracked().is_none());
    assert!(
        fixture
            .state
            .overlays
            .get_untracked()
            .range_marks
            .is_empty()
    );
}

#[wasm_bindgen_test]
async fn cf_manager_uses_both_selected_areas_for_coverage_and_new_rules() {
    use crate::state::ActiveDrawer;
    use ironcalc_base::{cf_types::CfRuleInput, types::Dxf};

    let mut model = empty_model();
    model
        .add_conditional_formatting(
            0,
            "A1",
            CfRuleInput::Blanks {
                format: Dxf::default(),
                stop_if_true: false,
            },
        )
        .expect("add a rule covering only the first area");
    let fixture = mount_worksheet(model);
    wait_for_frame(&fixture, 0, 0).await;
    let b2 = CellCoord { row: 2, col: 2 };
    run_grid_command(
        fixture.model,
        &fixture.state,
        GridCommand::AddArea {
            anchor: b2,
            focus: b2,
        },
        false,
    )
    .expect("add B2 to the A1 selection");
    fixture
        .state
        .active_drawer
        .set(Some(ActiveDrawer::ConditionalFormatting));
    next_frame().await;
    let doc = document();
    assert!(
        doc.query_selector(".cfm-covered #cf-rule-0")
            .unwrap()
            .is_some()
    );
    doc.get_element_by_id("cf-new")
        .expect("mounted New Rule button")
        .dyn_into::<web_sys::HtmlElement>()
        .expect("New Rule is an HTML button")
        .click();
    let draft = fixture
        .state
        .editing_cf_rule
        .get_untracked()
        .expect("new draft");
    assert_eq!(draft.range, "A1 B2");
}

#[wasm_bindgen_test]
async fn multiple_areas_share_the_paint_selection_and_block_single_area_edits() {
    use crate::input::{
        edit::{EditAction, execute_edit},
        format::{FormatAction, execute_format},
        nav::selection_snapshot,
        structure::{StructAction, execute_struct},
    };

    let mut model = empty_model();
    model.set_user_input(0, 1, 1, "1").unwrap();
    model.set_user_input(0, 2, 2, "2").unwrap();
    let fixture = mount_worksheet(model);
    wait_for_frame(&fixture, 0, 0).await;
    let previous = fixture.state.committed_frame.get_untracked();
    let target = CellCoord { row: 2, col: 2 };
    run_grid_command(
        fixture.model,
        &fixture.state,
        GridCommand::AddArea {
            anchor: target,
            focus: target,
        },
        false,
    )
    .unwrap();
    wait_for_commit(&fixture, previous).await;

    let selection = selection_snapshot(fixture.model, &fixture.state).unwrap();
    assert_eq!(selection.areas().len(), 2);
    assert_eq!(selection.active_cell(), target);
    assert!(selection.autofill_range().is_none());
    assert_eq!(
        fixture.state.overlays.get_untracked().selection_snapshot,
        Some(selection),
    );

    assert!(execute_struct(&StructAction::Delete, fixture.model, &fixture.state).is_err());
    assert!(execute_format(&FormatAction::ToggleBold, fixture.model, &fixture.state).is_err());
    assert!(execute_edit(&EditAction::EnterEditMode, fixture.model, &fixture.state).is_err());
    fixture.model.with_value(|model| {
        assert_eq!(model.get_cell_content(0, 1, 1).unwrap(), "1");
        assert_eq!(model.get_cell_content(0, 2, 2).unwrap(), "2");
    });
    assert!(fixture.state.editing_cell.get_untracked().is_none());
}

#[wasm_bindgen_test]
async fn cf_inspection_follows_the_active_cell_and_clears_old_pixels() {
    use crate::coord::CellArea;
    use crate::state::ActiveDrawer;
    use ironcalc_base::{cf_types::CfRuleInput, types::Dxf};

    let mut model = empty_model();
    for range in ["B2 B4", "C2 B2"] {
        model
            .add_conditional_formatting(
                0,
                range,
                CfRuleInput::Blanks {
                    format: Dxf::default(),
                    stop_if_true: false,
                },
            )
            .expect("add a rule covering B2");
    }
    let fixture = mount_worksheet(model);
    wait_for_frame(&fixture, 0, 0).await;
    fixture
        .state
        .active_drawer
        .set(Some(ActiveDrawer::ConditionalFormatting));
    next_frame().await;
    let canvas = document()
        .query_selector(".ws-grid")
        .unwrap()
        .unwrap()
        .dyn_into::<web_sys::HtmlCanvasElement>()
        .unwrap();
    // A1 has no rule. Use its unmarked frame as the pixel reference.
    let baseline = canvas.to_data_url().unwrap();
    let revision = fixture.state.render_revision.get_untracked();
    let select = |row, col| {
        let cell = CellCoord { row, col };
        run_grid_command(
            fixture.model,
            &fixture.state,
            GridCommand::Select {
                anchor: cell,
                focus: cell,
                reveal: SelectionReveal::PreserveViewport,
            },
            true,
        )
        .expect("select worksheet cell");
    };
    let button = document()
        .get_element_by_id("cf-rule-0")
        .unwrap()
        .dyn_into::<web_sys::HtmlElement>()
        .unwrap();
    let previous = fixture.state.committed_frame.get_untracked();
    button.click();
    wait_for_commit(&fixture, previous).await;
    assert_eq!(fixture.state.overlays.get_untracked().range_marks.len(), 2);
    assert!(
        canvas.to_data_url().unwrap() != baseline,
        "inspection paints the two areas"
    );
    let previous = fixture.state.committed_frame.get_untracked();
    select(2, 2);
    wait_for_commit(&fixture, previous).await;
    assert_eq!(
        document()
            .query_selector(".cfm-rule-select[aria-pressed=true]")
            .unwrap()
            .unwrap()
            .id(),
        "cf-rule-1",
        "inspect the first rule in priority order"
    );
    let overlays = fixture.state.overlays.get_untracked();
    assert_eq!(
        overlays
            .range_marks
            .iter()
            .map(|mark| CellArea::from(mark.range))
            .collect::<Vec<_>>(),
        [CellArea::from_cell(2, 3), CellArea::from_cell(2, 2)]
    );
    let previous = fixture.state.committed_frame.get_untracked();
    select(1, 1);
    wait_for_commit(&fixture, previous).await;
    assert!(
        fixture
            .state
            .overlays
            .get_untracked()
            .range_marks
            .is_empty(),
        "A1 still shows the previous rule's marks"
    );
    assert_eq!(
        document()
            .query_selector(".cfm-rule-select[aria-pressed=true]")
            .unwrap(),
        None
    );
    assert!(
        canvas.to_data_url().unwrap() == baseline,
        "returning to A1 restores its unmarked pixels"
    );
    assert_eq!(fixture.state.render_revision.get_untracked(), revision);
}
