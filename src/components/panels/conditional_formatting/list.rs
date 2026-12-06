//! Searchable, read-only manager with explicit edit and delete actions.
//! The mounted view retains filters and scroll while the editor is visible.

use ironcalc_base::cf_types::{CfRule, CfRuleInput, PeriodType, ValueOperator};
use ironcalc_base::types::Dxf;
use leptos::prelude::*;

use crate::events::{FormatEvent, SpreadsheetEvent};
use crate::model::{EvaluationMode, try_mutate};
use crate::state::{CfExit, CfRuleEditState, ModelStore, StatusMessage, WorkbookState};

/// Convert a stored `CfRule` back to a `CfRuleInput` for editing, or `None`
/// for the one shape the editor can't represent (Between/NotBetween date
/// rules) — editing those would silently drop their dates.
///
/// IronCalc stores a `dxf_id` in place of the inline `Dxf`, so the rule itself
/// can't reconstruct its own format. The caller resolves the real format via
/// `get_dxf_for_conditional_formatting` and passes it in here — preserving the
/// user's fill/font when re-opening a rule (the old branch dropped it with
/// `Dxf::default()`).
pub(super) fn cf_rule_to_input(rule: &CfRule, format: Dxf) -> Option<CfRuleInput> {
    Some(match rule {
        CfRule::ColorScale { thresholds } => CfRuleInput::ColorScale {
            thresholds: thresholds.clone(),
        },
        CfRule::CellIs {
            operator,
            formula,
            formula2,
            stop_if_true,
            ..
        } => CfRuleInput::CellIs {
            operator: operator.clone(),
            formula: formula.clone(),
            formula2: formula2.clone(),
            format,
            stop_if_true: *stop_if_true,
        },
        CfRule::Formula {
            formula,
            stop_if_true,
            ..
        } => CfRuleInput::Formula {
            formula: formula.clone(),
            format,
            stop_if_true: *stop_if_true,
        },
        CfRule::Text {
            operator,
            value,
            stop_if_true,
            ..
        } => CfRuleInput::Text {
            operator: operator.clone(),
            value: value.clone(),
            format,
            stop_if_true: *stop_if_true,
        },
        CfRule::DuplicateValues { stop_if_true, .. } => CfRuleInput::DuplicateValues {
            format,
            stop_if_true: *stop_if_true,
        },
        CfRule::Blanks { stop_if_true, .. } => CfRuleInput::Blanks {
            format,
            stop_if_true: *stop_if_true,
        },
        CfRule::UniqueValues { stop_if_true, .. } => CfRuleInput::UniqueValues {
            format,
            stop_if_true: *stop_if_true,
        },
        CfRule::NotBlanks { stop_if_true, .. } => CfRuleInput::NotBlanks {
            format,
            stop_if_true: *stop_if_true,
        },
        CfRule::Errors { stop_if_true, .. } => CfRuleInput::Errors {
            format,
            stop_if_true: *stop_if_true,
        },
        CfRule::NoErrors { stop_if_true, .. } => CfRuleInput::NoErrors {
            format,
            stop_if_true: *stop_if_true,
        },
        CfRule::AboveAverage { stop_if_true, .. } => CfRuleInput::AboveAverage {
            format,
            stop_if_true: *stop_if_true,
        },
        CfRule::BelowAverage { stop_if_true, .. } => CfRuleInput::BelowAverage {
            format,
            stop_if_true: *stop_if_true,
        },
        CfRule::Top10 {
            rank,
            percent,
            stop_if_true,
            ..
        } => CfRuleInput::Top10 {
            rank: *rank,
            percent: *percent,
            format,
            stop_if_true: *stop_if_true,
        },
        CfRule::Bottom10 {
            rank,
            percent,
            stop_if_true,
            ..
        } => CfRuleInput::Bottom10 {
            rank: *rank,
            percent: *percent,
            format,
            stop_if_true: *stop_if_true,
        },
        // Between/NotBetween date rules carry date1/date2 the editor has no
        // fields for (and the engine does not evaluate them yet) — guard them
        // like the other not-yet-editable types instead of dropping the dates.
        CfRule::TimePeriod {
            time_period: PeriodType::Between | PeriodType::NotBetween,
            ..
        } => return None,
        CfRule::TimePeriod {
            time_period,
            date1,
            date2,
            stop_if_true,
            ..
        } => CfRuleInput::TimePeriod {
            time_period: time_period.clone(),
            date1: date1.clone(),
            date2: date2.clone(),
            format,
            stop_if_true: *stop_if_true,
        },
        CfRule::DataBar {
            min,
            max,
            positive_color,
            negative_color,
            is_gradient,
            show_value,
        } => CfRuleInput::DataBar {
            min: min.clone(),
            max: max.clone(),
            positive_color: positive_color.clone(),
            negative_color: negative_color.clone(),
            is_gradient: *is_gradient,
            show_value: *show_value,
        },
        CfRule::IconSet {
            thresholds,
            show_value,
        } => CfRuleInput::IconSet {
            thresholds: thresholds.clone(),
            show_value: *show_value,
        },
        CfRule::IconRating {
            icon,
            color,
            thresholds,
            show_value,
        } => CfRuleInput::IconRating {
            icon: icon.clone(),
            color: color.clone(),
            thresholds: thresholds.clone(),
            show_value: *show_value,
        },
    })
}

#[component]
pub fn CfRuleList() -> impl IntoView {
    use super::{
        commands::PriorityMove,
        lifecycle::DraftOwner,
        presentation::{FormatSample, ManagerRules},
    };
    use crate::coord::{CellAddress, CellArea};
    use crate::input::nav::selection_snapshot;

    let state = expect_context::<WorkbookState>();
    let model = expect_context::<ModelStore>();
    let query = RwSignal::new(String::new());
    let selection_only = RwSignal::new(false);
    let inspected = Signal::derive(move || {
        state
            .cf_inspection
            .read()
            .with(|saved| saved.as_ref().map(|rule| rule.index as usize))
    });
    let scroll = RwSignal::new(0);
    let list_ref = NodeRef::<leptos::html::Div>::new();
    let active_cell = Memo::new(move |_| {
        let _ = state.events.navigation.get();
        let _ = state.events.structure.get();
        model.with_value(CellAddress::from_view)
    });
    let sheet = Memo::new(move |_| active_cell.get().sheet);
    let selection = Memo::new(move |_| {
        let _ = state.events.navigation.get();
        let _ = state.events.structure.get();
        selection_snapshot(model, &state).map_or_else(
            || vec![model.with_value(CellArea::from_view)],
            |snapshot| {
                snapshot
                    .areas()
                    .iter()
                    .map(|area| area.range().into())
                    .collect()
            },
        )
    });
    let data = Memo::new(move |_| {
        let _ = state.events.format.get();
        let _ = state.events.structure.get();
        let _ = state.events.theme.get();
        let _ = state.current_uuid.get();
        let owner = DraftOwner {
            workbook: state.workbook_generation.get_value(),
            structure: state.events.cf_structure_seq.get_value(),
            sheet: sheet.get(),
        };
        model.with_value(|model| ManagerRules::read(model, owner))
    });
    let visible = Memo::new(move |_| {
        let query = query.get();
        let only = selection_only.get();
        let selected = selection.get();
        data.get()
            .map(|data| {
                data.rows
                    .into_iter()
                    .filter(|row| row.matches(&query) && (!only || row.covers(&selected)))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    });
    // A changed source can reuse storage indices. Do not keep an uncertain inspection.
    Effect::new(move |_| {
        let data = data.get();
        if let Some(inspection) = state.cf_inspection.get_untracked()
            && !data.as_ref().is_ok_and(|data| {
                data.owner == inspection.owner && data.source == inspection.source
            })
        {
            state.cf_inspection.set(None);
        }
    });
    on_cleanup(move || state.cf_inspection.set(None));
    Effect::new(move |_| {
        if state.editing_cf_rule.get().is_none() {
            let position = scroll.get_untracked();
            request_animation_frame(move || {
                if let Some(list) = list_ref.try_get_untracked().flatten() {
                    list.set_scroll_top(position);
                }
            });
        }
    });
    // Follow coverage only when all matching rows are outside the visible list.
    Effect::new(move |_| {
        let selected = selection.get();
        let rows = visible.get();
        if state.editing_cf_rule.get_untracked().is_some() {
            return;
        }
        request_animation_frame(move || {
            let Some(list) = list_ref.try_get_untracked().flatten() else {
                return;
            };
            let bounds = list.get_bounding_client_rect();
            let matching = rows
                .iter()
                .filter(|row| row.covers(&selected))
                .filter_map(|row| {
                    document().get_element_by_id(&format!("cf-rule-{}", row.view.index))
                })
                .collect::<Vec<_>>();
            let any_visible = matching.iter().any(|row| {
                let rect = row.get_bounding_client_rect();
                rect.top() < bounds.bottom() && rect.bottom() > bounds.top()
            });
            if !any_visible && let Some(row) = matching.first() {
                let offset = row.get_bounding_client_rect().top() - bounds.top();
                list.set_scroll_top(list.scroll_top() + offset as i32);
            }
        });
    });

    let checked_data = move |index: usize| -> Result<ManagerRules, String> {
        let data = data.get_untracked()?;
        model.with_value(|model| {
            data.check(
                model,
                state.workbook_generation.get_value(),
                state.events.cf_structure_seq.get_value(),
                index as u32,
            )
        })?;
        Ok(data)
    };
    let inspect_rule = move |index: usize| {
        let result = checked_data(index).and_then(|data| {
            let row = data
                .rows
                .iter()
                .find(|row| row.view.index == index)
                .ok_or("The rule no longer exists")?;
            let areas = row.areas.clone()?;
            state
                .cf_inspection
                .set(Some(super::inspection::CfInspection {
                    owner: data.owner,
                    source: data.source,
                    index: index as u32,
                    areas,
                }));
            Ok(())
        });
        if let Err(error) = result {
            state.cf_inspection.set(None);
            state.status.set(Some(StatusMessage::Error(error)));
        }
    };
    // Follow the active cell. A manual rule choice survives scrolling and filtering.
    Effect::watch(
        move || active_cell.get(),
        move |cell, previous, _| {
            if previous.is_none_or(|last| last.sheet != cell.sheet)
                || state.editing_cf_rule.with_untracked(Option::is_some)
            {
                return;
            }
            let area = CellArea::from_cell(cell.row, cell.column);
            let index = data.with_untracked(|rules| {
                // IronCalc lists rules in priority order. Include rules hidden by a filter.
                rules
                    .as_ref()
                    .ok()?
                    .rows
                    .iter()
                    .find(|row| row.covers(&[area]))
                    .map(|row| row.view.index)
            });
            if index != inspected.get_untracked() {
                match index {
                    Some(index) => inspect_rule(index),
                    None => state.cf_inspection.set(None),
                }
            }
        },
        false,
    );
    let delete_rule = move |index: usize| {
        let result = checked_data(index).and_then(|data| {
            try_mutate(model, EvaluationMode::Immediate, |model| {
                model.delete_conditional_formatting(data.owner.sheet, index as u32)
            })?;
            state.emit_event(SpreadsheetEvent::Format(
                FormatEvent::ConditionalFormattingChanged {
                    sheet: data.owner.sheet,
                },
            ));
            state.cf_inspection.set(None);
            WorkbookState::focus_cf_element("cf-new");
            Ok(())
        });
        if let Err(error) = result {
            state.status.set(Some(StatusMessage::Error(error)));
        }
    };
    let edit_rule = move |index: usize| {
        let result = checked_data(index).and_then(|data| {
            let row = data
                .rows
                .iter()
                .find(|row| row.view.index == index)
                .ok_or("The rule no longer exists")?;
            if let Ok(areas) = &row.areas {
                state
                    .cf_inspection
                    .set(Some(super::inspection::CfInspection {
                        owner: data.owner,
                        source: data.source.clone(),
                        index: index as u32,
                        areas: areas.clone(),
                    }));
            }
            let format = model
                .with_value(|model| {
                    model.get_dxf_for_conditional_formatting(data.owner.sheet, index as u32)
                })?
                .unwrap_or_default();
            let rule = cf_rule_to_input(&row.view.cf_rule, format)
                .ok_or("This imported rule is read-only")?;
            let edit = CfRuleEditState {
                owner: data.owner,
                source: data.source.clone(),
                sheet: data.owner.sheet,
                index: Some(index as u32),
                range: row.view.range.clone(),
                rule,
            };
            state.request_cf_exit(CfExit::Edit(Box::new(edit)));
            WorkbookState::focus_cf_element("cf-editor-back");
            Ok(())
        });
        if let Err(error) = result {
            state.status.set(Some(StatusMessage::Error(error)));
        }
    };
    let duplicate_rule = move |index: usize| {
        let result = checked_data(index).and_then(|data| {
            let (range, rule) =
                model.with_value(|model| data.source.duplicate(model, index as u32))?;
            state.cf_inspection.set(None);
            state.request_cf_exit(CfExit::Edit(Box::new(CfRuleEditState {
                owner: data.owner,
                source: data.source,
                sheet: data.owner.sheet,
                index: None,
                range,
                rule,
            })));
            WorkbookState::focus_cf_element("cf-editor-back");
            Ok(())
        });
        if let Err(error) = result {
            state.status.set(Some(StatusMessage::Error(error)));
        }
    };
    let move_rule =
        move |index: usize, direction: PriorityMove| {
            if selection_only.get_untracked() || !query.get_untracked().trim().is_empty() {
                return;
            }
            let result =
                checked_data(index).and_then(|data| {
                    if !data.source.can_move(index as u32, direction) {
                        return Ok(());
                    }
                    try_mutate(model, EvaluationMode::Immediate, |model| {
                        data.source
                            .move_priority(model, index as u32, direction)
                            .map(|_| ())
                    })?;
                    let fresh = model.with_value(|model| ManagerRules::read(model, data.owner))?;
                    let row = fresh
                        .rows
                        .iter()
                        .find(|row| row.view.index == index)
                        .ok_or("The rule no longer exists")?;
                    state
                        .cf_inspection
                        .set(row.areas.as_ref().ok().map(|areas| {
                            super::inspection::CfInspection {
                                owner: data.owner,
                                source: fresh.source,
                                index: index as u32,
                                areas: areas.clone(),
                            }
                        }));
                    state.emit_event(SpreadsheetEvent::Format(
                        FormatEvent::ConditionalFormattingChanged {
                            sheet: data.owner.sheet,
                        },
                    ));
                    WorkbookState::focus_cf_element(&format!("cf-rule-{index}"));
                    Ok(())
                });
            if let Err(error) = result {
                state.status.set(Some(StatusMessage::Error(error)));
            }
        };
    let new_rule = move |_: web_sys::MouseEvent| {
        let owner = DraftOwner {
            workbook: state.workbook_generation.get_value(),
            structure: state.events.cf_structure_seq.get_value(),
            sheet: sheet.get_untracked(),
        };
        match model.with_value(|model| super::commands::SourceSnapshot::capture(model, owner.sheet))
        {
            Ok(source) => {
                state.request_cf_exit(CfExit::Edit(Box::new(CfRuleEditState {
                    owner,
                    source,
                    sheet: owner.sheet,
                    index: None,
                    range: selection.with_untracked(|areas| {
                        let active = model.with_value(CellAddress::from_view);
                        areas
                            .iter()
                            .map(|area| area.to_a1_relative(active))
                            .collect::<Vec<_>>()
                            .join(" ")
                    }),
                    rule: CfRuleInput::CellIs {
                        operator: ValueOperator::GreaterThan,
                        formula: String::new(),
                        formula2: None,
                        format: Dxf::default(),
                        stop_if_true: false,
                    },
                })));
                WorkbookState::focus_cf_element("cf-editor-back");
            }
            Err(error) => state.status.set(Some(StatusMessage::Error(error))),
        }
    };
    let empty_message = move || match data.get() {
        Err(error) => format!("Cannot read conditional formatting: {error}"),
        Ok(data) if data.rows.is_empty() => {
            "No rules on this sheet. Create a rule to get started.".into()
        }
        Ok(data)
            if selection_only.get()
                && !selection.with(|areas| data.rows.iter().any(|row| row.covers(areas))) =>
        {
            "No rules cover the current selection.".into()
        }
        Ok(_) => "No rules match this search. Clear the search to see more rules.".into(),
    };

    view! {
        <div class="cfm-list" style:display=move || if state.editing_cf_rule.get().is_some() { "none" } else { "flex" }>
            <div class="cfm-list-header">
                <span class="cfm-list-title">"Rules"</span>
                <button id="cf-new" class="cfm-btn-new" on:click=new_rule>"+ New Rule"</button>
            </div>
            <div class="cfm-manager-controls">
                <label for="cf-search">"Search rules"</label>
                <input id="cf-search" type="search" placeholder="Description, formula, or range" prop:value=move || query.get() on:input=move |event| query.set(event_target_value(&event)) />
                <label for="cf-scope">"Show rules for"</label>
                <select id="cf-scope" on:change=move |event| selection_only.set(event_target_value(&event) == "selection")>
                    <option value="sheet">"This sheet"</option>
                    <option value="selection">"Current selection"</option>
                </select>
                <p class="cfm-coverage-note">"Coverage means the rule's range overlaps the selection. It does not mean the condition is true."</p>
                <p class="cfm-manager-count" role="status">{move || {
                    let all = data.get().map(|data| data.rows.len()).unwrap_or_default();
                    let covering = data.get().map(|data| selection.with(|areas| data.rows.iter().filter(|row| row.covers(areas)).count())).unwrap_or_default();
                    format!("{} of {all} rules · {covering} cover selection", visible.get().len())
                }}</p>
                <Show when=move || inspected.get().is_some_and(|index| !visible.get().iter().any(|row| row.view.index == index))>
                    <p class="cfm-hidden-selection">"The selected rule is hidden by the filters."</p>
                </Show>
            </div>
            <div class="cfm-list-body" node_ref=list_ref on:scroll=move |_| { if state.editing_cf_rule.get_untracked().is_none() && let Some(list) = list_ref.try_get_untracked().flatten() { scroll.set(list.scroll_top()); } }>
                <Show when=move || !visible.get().is_empty() fallback=move || view! { <p class="cfm-empty" role="status">{empty_message}</p> }>
                    <For each=move || visible.get() key=move |row| (data.get_untracked().map(|rules| rules.owner.sheet).ok(), state.events.metadata_seq.get_value(), row.view.index) children=move |row| {
                        let index = row.view.index;
                        let selected = move || inspected.get() == Some(index);
                        let areas = row.areas.clone();
                        let covered = Memo::new(move |_| areas.as_ref().is_ok_and(|areas| selection.with(|selected| super::presentation::covers(areas, selected))));
                        let coverage_error = row.areas.as_ref().err().map(|error| format!("Coverage unavailable: {error}"));
                        let readonly = !row.editable;
                        let description_title = row.description.clone();
                        let area_text = Signal::stored(row.view.range.clone());
                        let can_raise = data.get_untracked().is_ok_and(|data| data.source.can_move(index as u32, PriorityMove::Raise));
                        let can_lower = data.get_untracked().is_ok_and(|data| data.source.can_move(index as u32, PriorityMove::Lower));
                        let filtered = move || selection_only.get() || !query.get().trim().is_empty();
                        let sample = match row.sample {
                            FormatSample::Text { style } => view! { <span class="cfm-sample" style=style title="Format sample">"Aa"</span> }.into_any(),
                            FormatSample::Scale { style } => view! { <span class="cfm-sample cfm-sample-scale" style=style title="Illustrative scale, low to high" aria-label="Color scale sample"></span> }.into_any(),
                            FormatSample::Bar { style } => view! { <span class="cfm-sample cfm-sample-bar" style=style title="Illustrative format: example values -5 and 10" aria-label="Data bar format sample for -5 and 10"></span> }.into_any(),
                            FormatSample::Icons(icons) => view! { <span class="cfm-sample cfm-sample-icons" title="Illustrative icons, in stored order">{icons.into_iter().map(|(symbol, color)| view! { <span style=format!("color:{color}")>{symbol}</span> }).collect_view()}</span> }.into_any(),
                        };
                        view! {
                            <article class="cfm-list-item" class:cfm-inspected=selected class:cfm-covered=move || covered.get()>
                                <div class="cfm-priority" role="group" aria-label=format!("Rule priority {}", row.position)>
                                    <button class="cfm-item-raise" aria-label="Raise rule priority" title="Raise rule priority" disabled=move || !can_raise || filtered() on:click=move |_| move_rule(index, PriorityMove::Raise)>
                                        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="m6 15 6-6 6 6"/></svg>
                                    </button>
                                    <span class="cfm-rule-position" title=format!("Priority order {} (stored priority {})", row.position, row.view.priority)>{row.position}</span>
                                    <button class="cfm-item-lower" aria-label="Lower rule priority" title="Lower rule priority" disabled=move || !can_lower || filtered() on:click=move |_| move_rule(index, PriorityMove::Lower)>
                                        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="m6 9 6 6 6-6"/></svg>
                                    </button>
                                </div>
                                <button id=format!("cf-rule-{index}") class="cfm-rule-select" aria-pressed=move || selected().to_string() on:click=move |_| inspect_rule(index)>
                                    {sample}
                                    <span class="cfm-rule-details">
                                        <span class="cfm-item-label" id=format!("cf-rule-label-{index}") title=description_title>{row.description}</span>
                                        <span class="cfm-item-range">{row.view.range}</span>
                                        <span class="cfm-rule-flags">{row.flags.join(" · ")}</span>
                                        <span class="cfm-coverage" hidden=move || !covered.get()>"Covers selection"</span>
                                        {coverage_error.map(|error| view! { <span class="cfm-rule-warning">{error}</span> })}
                                        {readonly.then(|| view! { <span class="cfm-rule-warning">"Read-only: this imported date rule has no editor. Its dates are preserved."</span> })}
                                    </span>
                                    <Show when=selected>
                                        <super::inspection::CfAreaLabels text=area_text />
                                    </Show>
                                </button>
                                <div class="cfm-rule-actions" role="group" aria-labelledby=format!("cf-rule-label-{index}")>
                                    <button class="cfm-item-edit" aria-label="Edit rule" title="Edit rule" disabled=readonly on:click=move |_| edit_rule(index)>
                                        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="m4 16-1 5 5-1L20 8a2.8 2.8 0 0 0-4-4Z M14 6l4 4"/></svg>
                                    </button>
                                    <button class="cfm-item-duplicate" aria-label="Duplicate rule" title="Duplicate rule" disabled=readonly on:click=move |_| duplicate_rule(index)>
                                        <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="8" y="8" width="12" height="13" rx="2"/><path d="M15 5V4a1 1 0 0 0-1-1H5a2 2 0 0 0-2 2v10a1 1 0 0 0 1 1h1"/></svg>
                                    </button>
                                    <button class="cfm-item-delete" aria-label="Delete rule" title="Delete rule" on:click=move |_| delete_rule(index)>
                                        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3 6h18 M9 6V3h6v3 M6 6l1 15h10l1-15 M10 10v7 M14 10v7"/></svg>
                                    </button>
                                </div>
                            </article>
                        }
                    } />
                </Show>
            </div>
        </div>
    }
}
