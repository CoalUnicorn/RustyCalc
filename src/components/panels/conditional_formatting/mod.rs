//! "Conditional Formatting" right-drawer panel.
//!
//! Layout: rule list on the left, rule editor on the right. Selecting a row
//! populates the editor; the editor's Save / Delete / New buttons drive the
//! CRUD methods on `ironcalc_base::UserModel`.
//!
//! Mounts only while [`WorkbookState::active_drawer`] is
//! `Some(ActiveDrawer::ConditionalFormatting)`.

use leptos::prelude::*;

use crate::components::ui::drawer::{Drawer, DrawerWidth};
use crate::state::WorkbookState;
use crate::state::{ActiveDrawer, CfExit};

pub(crate) mod commands;
mod draft;
pub mod editor;
pub(crate) mod lifecycle;
pub mod list;
mod ranges;

use editor::CfRuleEditor;
use list::CfRuleList;

#[component]
pub fn ConditionalFormattingDialog() -> impl IntoView {
    let state = expect_context::<WorkbookState>();

    let close = Callback::new(move |_: ()| state.request_cf_exit(CfExit::Drawer(None)));
    let escape = Callback::new(move |_: ()| {
        if state.cf_exit.get_untracked().is_some() {
            state.cf_exit.set(None);
            return;
        }
        if state.range_capture.get_untracked().is_some() {
            state.range_capture.set(None);
            return;
        }
        let destination = if state.editing_cf_rule.get_untracked().is_some() {
            CfExit::Manager
        } else {
            CfExit::Drawer(None)
        };
        state.request_cf_exit(destination);
    });

    view! {
        <Show when=move || matches!(state.active_drawer.get(), Some(ActiveDrawer::ConditionalFormatting))>
            <Drawer title="Conditional Formatting" on_close=close on_escape=escape width=DrawerWidth::Large>
                <Show when=move || state.cf_exit.get().is_some()>
                    <div class="cfm-exit" role="alertdialog" aria-label="Discard changes?">
                        <p>"Discard changes?"</p>
                        <button on:click=move |_| state.cf_exit.set(None)>"Keep editing"</button>
                        <button on:click=move |_| {
                            if let Some(destination) = state.cf_exit.get_untracked() { state.finish_cf_exit(destination); }
                        }>"Discard"</button>
                    </div>
                </Show>
                <Show when=move || state.cf_conflict.get().is_some()>
                    <p class="cfm-conflict" role="status">{move || state.cf_conflict.get().unwrap_or_default()}</p>
                </Show>
                <div class="cfm">
                    <CfRuleList />
                    <CfRuleEditor />
                </div>
            </Drawer>
        </Show>
    }
}
