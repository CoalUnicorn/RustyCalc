//! A source-owned formula field for secondary values and thresholds.
use crate::{
    components::ui::formula_field::FormulaField,
    coord::{CellAddress, TextRef, selection_a1_relative},
    input::formula::{analyze_formula, splice_ref, utf16_offset_to_byte},
    model::{SheetRoster, frontend_model::DefinedNameManager},
    state::{CfFormulaField, ModelStore, RangeCaptureTarget, WorkbookState},
};
use leptos::prelude::*;

#[component]
pub(super) fn CfFormulaValue(value: RwSignal<String>, field: CfFormulaField) -> impl IntoView {
    let state = expect_context::<WorkbookState>();
    let model = expect_context::<ModelStore>();
    let owner = state.editing_cf_rule.get_untracked().map(|edit| edit.owner);
    let target = RangeCaptureTarget::CfFormulaField(field);
    let cursor = RwSignal::new(0usize);
    let previous = RwSignal::new(None::<TextRef>);
    let allowed = move || {
        owner.is_some_and(|owner| {
            state
                .editing_cf_rule
                .get_untracked()
                .is_some_and(|edit| edit.owner == owner)
                && owner.can_capture(
                    state.workbook_generation.get_value(),
                    state.events.cf_structure_seq.get_value(),
                    model.with_value(|model| model.get_selected_sheet()),
                )
                && state.cf_conflict.get_untracked().is_none()
        })
    };
    let analysis = Memo::new(move |_| {
        let _ = state.events.content.get();
        let _ = state.events.structure.get();
        let text = value.get();
        model.with_value(|model| {
            analyze_formula(
                &text,
                CellAddress {
                    sheet: owner.map_or(0, |owner| owner.sheet),
                    row: 1,
                    column: 1,
                },
                &model.get_sheet_names(),
                &model.get_defined_names(),
            )
        })
    });
    Effect::new(move |_| {
        if state.range_capture.get() != Some(target) {
            previous.set(None);
        }
    });
    Effect::new(move |_| {
        let events = state.events.navigation.get();
        if state.range_capture.get_untracked() != Some(target) {
            return;
        }
        if !allowed() {
            state.range_capture.set(None);
            previous.set(None);
            return;
        }
        if !events
            .iter()
            .any(crate::events::NavigationEvent::selects_cells)
            || !crate::input::nav::require_single_area(model, &state)
        {
            return;
        }
        let range = model.with_value(selection_a1_relative);
        let span = previous
            .get_untracked()
            .unwrap_or_else(|| TextRef::at(cursor.get_untracked()));
        let (text, span) = splice_ref(&value.get_untracked(), span, &range);
        cursor.set(span.end);
        previous.set(Some(span));
        value.set(text);
    });
    on_cleanup(move || {
        if state.range_capture.get_untracked() == Some(target) {
            state.range_capture.set(None);
        }
    });
    view! {
        <div class="rp-wrap">
            <FormulaField value=value
                refs=Signal::derive(move || analysis.with(|analysis| analysis.refs().to_vec()))
                is_error=Signal::derive(move || analysis.with(|analysis| analysis.has_any_error()))
                on_input=Callback::new(move |(text, position): (String, usize)| {
                    cursor.set(utf16_offset_to_byte(&text, position)); value.set(text);
                    previous.set(None);
                    if state.range_capture.get_untracked() == Some(target) { state.range_capture.set(None); }
                })
                on_cursor=Callback::new(move |position| cursor.set(utf16_offset_to_byte(&value.get_untracked(), position)))
                placeholder="Value or formula" />
            <button type="button" class="rp-arm" class:rp-arm-active=move || state.range_capture.get() == Some(target)
                title="Insert range reference from grid" aria-label="Insert range reference from grid"
                on:click=move |_| {
                    if state.range_capture.get_untracked() == Some(target) { state.range_capture.set(None); }
                    else if allowed() && crate::input::nav::require_single_area(model, &state) {
                        previous.set(None);
                        state.range_capture.set(Some(target));
                    }
                }>"⊞"</button>
        </div>
    }
}
