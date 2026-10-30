//! "Names" toolbar button — opens the Manage Named Ranges modal.

use leptos::prelude::*;

use super::icon::{Icon, SheetIcon};
use crate::state::WorkbookState;
use crate::state::{ActiveDrawer, CfExit};

#[component]
pub fn NamedRangesButton() -> impl IntoView {
    let state = expect_context::<WorkbookState>();
    let on_click = move |_: web_sys::MouseEvent| {
        state.range_capture.set(None);
        state.request_cf_exit(CfExit::Drawer(Some(ActiveDrawer::NamedRanges)));
    };
    view! {
        <button id="named-ranges-open"
            class="tb-btn"
            title="Manage named ranges"
            on:click=on_click
        >
            <Icon icon=SheetIcon::NamedRange /> "Names"
        </button>
    }
}
