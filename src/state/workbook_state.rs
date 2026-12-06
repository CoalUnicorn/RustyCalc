//! The top-level transient UI state struct shared across all components.

use gloo_storage::Storage as GlooStorage;
use iron_canvas::OverlayState;
use ironcalc_base::UserModel;
use ironcalc_base::cf_types::CfRuleInput;
use leptos::prelude::*;

use crate::components::panels::conditional_formatting::commands::SourceSnapshot;
use crate::coord::{CellAddress, RefNode, SheetRange};
use crate::events::*;
use crate::input::{mouse::CanvasHandle, nav::GridNavigation};
use crate::model::CssColor;
use crate::storage::WorkbookId;

use super::autoscroll::AutoscrollState;
use super::context_menu::ContextMenuState;
use super::cursor_hint::CursorHint;
use super::drag::DragState;
use super::editing_cell::{EditFocus, EditingCell};
use super::named_range::EditingDefinedName;
use super::split::Split;
use super::status::StatusMessage;

pub type ModelStore = StoredValue<UserModel<'static>, LocalStorage>;

#[derive(Clone, Copy)]
pub struct WorkbookState {
    pub events: EventBus,
    pub(crate) current_uuid: Split<Option<WorkbookId>>,
    pub(crate) recent_colors: Split<Vec<CssColor>>,
    pub(crate) editing_cell: Split<Option<EditingCell>>,
    pub(crate) formula_input_ref: NodeRef<leptos::html::Textarea>,
    pub(crate) cell_editor_ref: NodeRef<leptos::html::Textarea>,
    pub(crate) drag: Split<DragState>,
    /// Idle-hover cursor style hint; written by `handle_mousemove`'s
    /// `buttons() == 0` branch after a `resize_handle_at` + `hit_test`
    /// probe. The worksheet `class=` memo composes this with `drag`.
    pub(crate) hover_cursor: Split<CursorHint>,
    /// Cell under the idle pointer when a committed hyperlink covers it, as
    /// `(row, column)`. Only the address is stored: the link itself is
    /// re-read from the canvas on every commit, so a deleted or moved link
    /// never keeps a stale tooltip.
    pub(crate) hover_link: Split<Option<(i32, i32)>>,
    /// Canvas-local pointer position of the idle hover, `None` while the
    /// pointer is outside the grid. The committed-frame effect re-probes it,
    /// so a scroll, a sheet switch or a link edit re-hit-tests the cell that
    /// is under the pointer now, not the one that was there when the pointer
    /// last moved.
    pub(crate) hover_pointer: Split<Option<(f64, f64)>>,
    /// Bumped by the render loop after a frame commits. A commit is the first
    /// moment the committed link index and the pane geometry agree with what
    /// is on screen, so hover state derived from them is revalidated on this
    /// signal: reading it from an input event describes the previous frame,
    /// because that event only schedules the paint which produces the next.
    pub(crate) committed_frame: Split<u64>,
    /// Paint payload the subscribe Effect publishes for the scene renderer:
    /// selection ranges, active cell, clipboard range and formula references.
    /// The rAF loop reads it when it builds the frame request.
    pub(crate) overlays: Split<OverlayState>,
    /// Monotonic identity for the active workbook model. Committed canvas
    /// queries only apply while the frame belongs to this model.
    pub(crate) workbook_generation: StoredValue<u64, LocalStorage>,
    /// Monotonic revision the render loop stamps into each `RenderRequest`.
    /// Bumped by the subscribe Effect on content-class events; it identifies
    /// the source document for committed-frame queries.
    pub(crate) render_revision: Split<u64>,
    pub(crate) context_menu: Split<Option<ContextMenuState>>,
    pub(crate) status: Split<Option<StatusMessage>>,
    pub(crate) autoscroll: AutoscrollState,
    pub(crate) canvas_handle: CanvasHandle,
    pub(crate) grid_navigation: StoredValue<GridNavigation, LocalStorage>,
    /// Which drawer panel (if any) is open — see [`ActiveDrawer`].
    pub(crate) active_drawer: Split<Option<ActiveDrawer>>,
    /// Selected / in-progress row in the Manage Named Ranges dialog.
    /// `None` while no row is being edited (initial state, or after Save /
    /// Cancel). The dialog's `<FormulaInput>` reads/writes through this signal
    /// via the shared [`crate::input::formula::sync_edit`] helper.
    pub(crate) editing_named_range: Split<Option<EditingDefinedName>>,
    /// In-progress rule edit for the CF dialog. `None` while no rule is being
    /// edited (initial state, or after Save / Cancel).
    pub(crate) editing_cf_rule: Split<Option<CfRuleEditState>>,
    pub(crate) cf_exit: Split<Option<CfExit>>,
    pub(crate) cf_conflict: Split<Option<String>>,
    pub(crate) cf_dirty: StoredValue<Option<Callback<(), bool>>, LocalStorage>,
    pub(crate) cf_inspection:
        Split<Option<crate::components::panels::conditional_formatting::inspection::CfInspection>>,
    pub(crate) cf_draft_inspection: Split<
        Option<crate::components::panels::conditional_formatting::inspection::CfDraftInspection>,
    >,
    /// Which drawer range field (if any) is currently "armed" to capture the
    /// grid selection. `None` means no field is listening. While `Some`, an
    /// `Effect` in the `RangePickerInput` mirrors every selection change into
    /// that field's text. See [`RangeCaptureTarget`].
    pub(crate) range_capture: Split<Option<RangeCaptureTarget>>,
}

/// Identifies the drawer field that is armed to receive grid selections.
/// Stored in [`WorkbookState::range_capture`]; only one field is ever armed,
/// so picking a range for one target implicitly cancels any other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeCaptureTarget {
    /// The Conditional Formatting "Apply to" range (sheet-relative `B2:D8`).
    CfRange,
    /// The Conditional Formatting "Value / Formula" field — a grid selection
    /// splices a reference into the formula at the caret (point-mode insert),
    /// rather than replacing the whole field like [`Self::CfRange`].
    CfFormula,
    CfFormulaField(CfFormulaField),
    /// The Named Range "Refers to" formula (qualified absolute `Sheet1!$B$2:$D$8`).
    NamedRange,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CfFormulaField {
    SecondValue,
    BarMinimum,
    BarMaximum,
    ScaleStop(usize),
    IconThreshold(usize),
    RatingThreshold(usize),
}

/// Which drawer panel (if any) is currently open on the right side.
/// Replaces the independent `cf_dialog_open` / `named_ranges_modal_open`
/// bools — the `Option` guarantees mutual exclusion: only one drawer at a
/// time, one document-level Esc listener, one z-index slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveDrawer {
    ConditionalFormatting,
    NamedRanges,
}

/// In-progress edit state for the conditional formatting rule editor.
/// `None` when no rule is being edited (initial state, or after Save/Cancel).
#[derive(Debug, Clone)]
pub struct CfRuleEditState {
    pub(crate) owner: crate::components::panels::conditional_formatting::lifecycle::DraftOwner,
    pub(crate) source: SourceSnapshot,
    /// The sheet this rule belongs to, pinned when the edit begins. The CF
    /// drawer is non-modal, so without this Save would target whatever sheet is
    /// active at click time, not the one the rule was opened from (#18).
    pub sheet: u32,
    /// `None` for new rules; `Some(idx)` for editing an existing rule at that index.
    pub index: Option<u32>,
    /// The sqref range (e.g. "A1:C10") — user can type or use cell selection.
    pub range: String,
    /// The rule being constructed, using IronCalc's `CfRuleInput`.
    pub rule: CfRuleInput,
}

/// The destination stays pending while the editor retains its local input.
#[derive(Clone, Debug)]
pub(crate) enum CfExit {
    Manager,
    Drawer(Option<ActiveDrawer>),
    Edit(Box<CfRuleEditState>),
}

impl WorkbookState {
    pub fn new(events: EventBus) -> Self {
        // Load recent colors from localStorage (CssColor is serde-transparent, same JSON as String)
        let recent_colors: Vec<CssColor> =
            <gloo_storage::LocalStorage as GlooStorage>::get("rustycalc_recent_colors")
                .unwrap_or_default();

        Self {
            events,
            current_uuid: Split::new(None),
            recent_colors: Split::new(recent_colors),
            editing_cell: Split::new(None),
            formula_input_ref: NodeRef::new(),
            cell_editor_ref: NodeRef::new(),
            drag: Split::new(DragState::Idle),
            hover_cursor: Split::new(CursorHint::default()),
            hover_link: Split::new(None),
            hover_pointer: Split::new(None),
            committed_frame: Split::new(0),
            overlays: Split::new(OverlayState::default()),
            workbook_generation: StoredValue::new_local(0),
            render_revision: Split::new(0),
            context_menu: Split::new(None),
            status: Split::new(None),
            autoscroll: AutoscrollState::new(),
            canvas_handle: StoredValue::new_local(None),
            grid_navigation: StoredValue::new_local(GridNavigation::default()),
            active_drawer: Split::new(None),
            editing_named_range: Split::new(None),
            editing_cf_rule: Split::new(None),
            cf_exit: Split::new(None),
            cf_conflict: Split::new(None),
            cf_dirty: StoredValue::new_local(None),
            cf_inspection: Split::new(None),
            cf_draft_inspection: Split::new(None),
            range_capture: Split::new(None),
        }
    }

    pub(crate) fn request_cf_exit(&self, destination: CfExit) {
        self.range_capture.set(None);
        let dirty = self.cf_dirty.get_value().is_some_and(|check| check.run(()));
        if self.editing_cf_rule.get_untracked().is_some() && dirty {
            self.cf_exit.set(Some(destination));
        } else {
            self.finish_cf_exit(destination);
        }
    }

    pub(crate) fn finish_cf_exit(&self, destination: CfExit) {
        self.range_capture.set(None);
        self.cf_exit.set(None);
        self.cf_conflict.set(None);
        match destination {
            CfExit::Edit(edit) => self.editing_cf_rule.set(Some(*edit)),
            CfExit::Manager => {
                let index = self.editing_cf_rule.get_untracked().and_then(|e| e.index);
                self.editing_cf_rule.set(None);
                if let Some(index) = index {
                    Self::focus_cf_element(&format!("cf-rule-{index}"));
                } else {
                    Self::focus_cf_element("cf-new");
                }
            }
            CfExit::Drawer(destination) => {
                self.cf_inspection.set(None);
                self.cf_draft_inspection.set(None);
                self.editing_cf_rule.set(None);
                self.active_drawer.set(destination);
                Self::focus_cf_element(match destination {
                    Some(ActiveDrawer::ConditionalFormatting) => "cf-new",
                    Some(ActiveDrawer::NamedRanges) => "named-ranges-open",
                    None => "cf-open",
                });
            }
        }
    }

    pub(crate) fn focus_cf_element(id: &str) {
        #[cfg(target_arch = "wasm32")]
        {
            use wasm_bindgen::JsCast;
            let id = id.to_string();
            // Rule rows may be replaced by the same action's format event.
            request_animation_frame(move || {
                if let Some(element) = document()
                    .get_element_by_id(&id)
                    .or_else(|| document().get_element_by_id("cf-new"))
                    .or_else(|| document().get_element_by_id("workbook"))
                    .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
                {
                    let _ = element.focus();
                }
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = id;
    }

    pub(crate) fn advance_workbook_generation(&self) {
        self.grid_navigation.update_value(GridNavigation::reset);
        self.workbook_generation.update_value(|generation| {
            *generation = generation.wrapping_add(1);
        });
    }

    /// Reset all transient view/edit state to its initial (post-`new`) values.
    /// Call this whenever the active workbook is swapped: the CF/named-range
    /// drawers are non-modal and resolve their target lazily, so a rule left
    /// mid-edit could Save into the new workbook, or an armed range capture
    /// could point at a sheet that no longer exists
    /// (#22). `DocumentReset` can't drive this — row/col ops emit it too and
    /// must not wipe open drawers.
    pub(crate) fn reset_view_state(&self) {
        self.editing_cell.set(None);
        self.autoscroll.cancel();
        self.drag.set(DragState::Idle);
        self.hover_link.set(None);
        self.active_drawer.set(None);
        self.editing_named_range.set(None);
        self.editing_cf_rule.set(None);
        self.cf_exit.set(None);
        self.cf_conflict.set(None);
        self.range_capture.set(None);
        self.cf_inspection.set(None);
        self.cf_draft_inspection.set(None);
    }

    /// Active point-mode reference as a `RefNode`, or a 1x1 reference at the
    /// current cell when point-mode hasn't started yet.
    ///
    /// Returning `RefNode` (not `CellArea`) preserves absolute-flag and
    /// sheet-qualification state end-to-end: `try_point_move` never has to
    /// rebuild what the drag state already carries.
    pub(crate) fn effective_point_ref(&self, model: ModelStore) -> RefNode {
        if let DragState::Pointing { ref_node, .. } = self.drag.get_untracked() {
            ref_node
        } else {
            let editing = model.with_value(CellAddress::from_view);
            let area = SheetRange::from_cell(editing.sheet, editing.row, editing.column);
            RefNode::from_cell_area(area, editing, "")
        }
    }

    //  Event System (delegates to EventBus)

    pub fn emit_event(&self, event: SpreadsheetEvent) {
        self.check_selection_coordinates(&event);
        self.events.emit_event(event);
    }

    pub fn emit_events(&self, new_events: impl IntoIterator<Item = SpreadsheetEvent>) {
        self.events
            .emit_events(new_events.into_iter().inspect(|event| {
                self.check_selection_coordinates(event);
            }));
    }

    fn check_selection_coordinates(&self, event: &SpreadsheetEvent) {
        match event {
            SpreadsheetEvent::Structure(StructureEvent::DocumentReset) => {
                self.grid_navigation
                    .update_value(GridNavigation::discard_selections);
            }
            SpreadsheetEvent::Structure(
                StructureEvent::StructureChanged(_)
                | StructureEvent::ColumnMoved { .. }
                | StructureEvent::RowMoved { .. }
                | StructureEvent::MergedCellsChanged { .. },
            ) => {
                self.grid_navigation
                    .update_value(GridNavigation::discard_active_selection);
            }
            _ => {}
        }
    }

    /// Add a color to the recent colors list
    ///
    /// - Moves color to front if already exists
    /// - Limits list to 16 colors maximum
    /// - Persists to localStorage
    /// - Ignores colors already in COLOR_PALETTE
    pub fn add_recent_color(&self, color: &str) {
        use crate::theme::COLOR_PALETTE;

        // Don't add colors that are already in the standard palette
        if COLOR_PALETTE.contains(&color) {
            return;
        }

        // Normalize color.
        let normalized = CssColor::new(color);

        self.recent_colors.update(|colors| {
            // Remove if already exists
            colors.retain(|c| c != &normalized);

            // Add to front
            colors.insert(0, normalized);

            // Limit to 16 colors
            colors.truncate(16);
        });

        // Convert to Vec<CssColor> for storage and event (same JSON representation)
        let string_colors: Vec<CssColor> = self
            .recent_colors
            .with_untracked(|colors| colors.iter().map(|c| c.to_owned()).collect());
        <gloo_storage::LocalStorage as GlooStorage>::set("rustycalc_recent_colors", &string_colors)
            .ok();

        self.emit_events([
            SpreadsheetEvent::Format(FormatEvent::RecentColorsUpdated {
                colors: string_colors.clone(),
            }),
            SpreadsheetEvent::Format(FormatEvent::DocumentColorsChanged {
                colors: string_colors,
            }),
        ]);
    }

    /// Restore keyboard focus to whichever formula input the user was editing.
    ///
    /// Called after point-mode mouse drags so the user can continue typing
    /// the formula without clicking again.
    pub fn refocus_formula_input(&self) {
        use wasm_bindgen::JsCast;
        let Some(edit) = self.editing_cell.get_untracked() else {
            return;
        };
        match edit.focus {
            EditFocus::FormulaBar => {
                if let Some(el) = self.formula_input_ref.get_untracked() {
                    el.focus().ok();
                }
            }
            EditFocus::Cell => {
                if let Some(el) = self.cell_editor_ref.get_untracked() {
                    el.unchecked_into::<web_sys::HtmlElement>().focus().ok();
                }
            }
        }
    }
}
