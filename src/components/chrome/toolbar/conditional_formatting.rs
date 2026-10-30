//! "Cond. Format" toolbar button — opens the Conditional Formatting modal.

use leptos::prelude::*;

use crate::state::WorkbookState;
use crate::state::{ActiveDrawer, CfExit};

#[component]
pub fn ConditionalFormattingButton() -> impl IntoView {
    let state = expect_context::<WorkbookState>();
    let on_click = move |_: web_sys::MouseEvent| {
        state.range_capture.set(None);
        state.request_cf_exit(CfExit::Drawer(Some(ActiveDrawer::ConditionalFormatting)));
    };
    view! {
        <button id="cf-open" class="tb-btn" title="Conditional formatting" on:click=on_click>
            "Cond. Format"
        </button>
    }
}
