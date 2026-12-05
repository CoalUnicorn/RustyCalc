//! Pure key + modifier classification — maps a keyboard event to a
//! [`SpreadsheetAction`], with no DOM access and no side effects.
//!
//! This is the file new contributors touch when adding a shortcut. Keep it
//! free of dispatch glue and state — both belong in
//! [`super::dispatch`].

use crate::input::{
    edit::EditAction, format::FormatAction, nav::NavAction, structure::StructAction,
};
use crate::model::ArrowKey;
use crate::state::{EditMode, EditingCell};

use crate::input::action::SpreadsheetAction;
use iron_canvas_core::navigation::{
    BindingProfile, NavigationIntent, NavigationKey, NavigationModifiers, TraversalAxis,
    TraversalDirection,
};

/// Keyboard modifier state at the time of a key event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyMod {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// Map a keyboard event to a `SpreadsheetAction`, or `None` if unhandled.
///
/// This function is pure - no side effects, no DOM access.
///
/// Point-mode arrow navigation is excluded: it requires reading the
/// textarea cursor position from the DOM, so it is handled as a pre-check
/// in the keydown closure before this function is called.
pub fn classify_key(
    key: &str,
    mods: KeyMod,
    edit: Option<&EditingCell>,
) -> Option<SpreadsheetAction> {
    use crate::input::action::SpreadsheetAction::*;
    use ArrowKey::*;

    let ctrl = mods.ctrl;
    let shift = mods.shift;
    let alt = mods.alt;

    // While editing
    if let Some(e) = edit {
        return match key {
            "Enter" if ctrl && shift => Some(Edit(EditAction::CommitArrayAndNavigate(Down))),
            // NOTE: Alt+Enter (newline insert) is handled in the workbook keydown
            // handler *before* classify — it needs the DOM caret. It never
            // reaches here.
            "Enter" => Some(Edit(EditAction::CommitAndNavigate(Down))),
            "Tab" if shift => Some(Edit(EditAction::CommitAndNavigate(Left))),
            "Tab" => Some(Edit(EditAction::CommitAndNavigate(Right))),
            "Escape" => Some(Edit(EditAction::Cancel)),
            "ArrowDown" if e.mode == EditMode::Accept => {
                Some(Edit(EditAction::CommitAndNavigate(Down)))
            }
            "ArrowUp" if e.mode == EditMode::Accept => {
                Some(Edit(EditAction::CommitAndNavigate(Up)))
            }
            "ArrowLeft" if e.mode == EditMode::Accept => {
                Some(Edit(EditAction::CommitAndNavigate(Left)))
            }
            "ArrowRight" if e.mode == EditMode::Accept => {
                Some(Edit(EditAction::CommitAndNavigate(Right)))
            }
            _ => None,
        };
    }

    // Not editing

    // Ctrl-only (no shift, no alt).
    if ctrl && !shift && !alt {
        match key.to_lowercase().as_str() {
            "z" => return Some(Structure(StructAction::Undo)),
            "y" => return Some(Structure(StructAction::Redo)),
            "b" => return Some(Format(FormatAction::ToggleBold)),
            "i" => return Some(Format(FormatAction::ToggleItalic)),
            "u" => return Some(Format(FormatAction::ToggleUnderline)),
            "c" => return Some(Copy),
            "x" => return Some(Cut),
            "v" => return Some(Paste),
            _ => {}
        }
        if key == "-" {
            return Some(Structure(StructAction::DeleteRows));
        }
    }

    // Ctrl+Alt (no shift): delete columns.
    if ctrl && !shift && alt {
        return match key {
            "-" => Some(Structure(StructAction::DeleteColumns)),
            _ => None,
        };
    }

    // Ctrl+Shift (no alt): structural edits.
    if ctrl && shift && !alt {
        return match key {
            "Delete" => Some(Structure(StructAction::ClearAll)),
            "=" | "+" => Some(Structure(StructAction::InsertRows)),
            _ => None,
        };
    }

    // Ctrl+Shift+Alt: insert columns.
    if ctrl && shift && alt {
        return match key {
            "=" | "+" => Some(Structure(StructAction::InsertColumns)),
            _ => None,
        };
    }

    // Alt-only (no ctrl, no shift): sheet navigation.
    if alt && !ctrl && !shift {
        return match key {
            "ArrowDown" => Some(Nav(NavAction::SwitchSheet(1))),
            "ArrowUp" => Some(Nav(NavAction::SwitchSheet(-1))),
            _ => None,
        };
    }

    // Keep the host's Shift+Enter direction and the shifted forms of Home,
    // End and the page keys. Shared bindings cover the movement itself.
    if key == "Enter" && shift && !ctrl && !alt {
        return Some(Nav(NavAction::Grid(NavigationIntent::Traverse {
            axis: TraversalAxis::Columns,
            direction: TraversalDirection::Forward,
        })));
    }
    if key != "Escape"
        && let Some(intent) = NavigationKey::from_key(key).and_then(|key| {
            key.classify(
                NavigationModifiers {
                    primary: ctrl,
                    shift: shift
                        && !matches!(
                            key,
                            NavigationKey::Home
                                | NavigationKey::End
                                | NavigationKey::PageUp
                                | NavigationKey::PageDown
                        ),
                    alt,
                    alt_graph: false,
                },
                BindingProfile::Basic,
            )
        })
    {
        return Some(Nav(NavAction::Grid(intent)));
    }

    // Any remaining modifier combination is not handled here.
    if ctrl || alt {
        return None;
    }

    // Plain keys - no modifiers.
    match key {
        "Delete" => Some(Structure(StructAction::Delete)),
        "Escape" => Some(Edit(EditAction::Cancel)),
        "F2" => Some(Edit(EditAction::EnterEditMode)),
        k if is_printable(k) => Some(Edit(EditAction::Start(k.to_owned()))),
        _ => None,
    }
}

/// True for single printable characters that should start a cell edit.
fn is_printable(key: &str) -> bool {
    key.chars().count() == 1 && key.as_bytes()[0] >= 0x20
}

/// Test-only constructor shortcuts so test call sites don't repeat struct literals.
#[cfg(test)]
impl KeyMod {
    pub fn none() -> Self {
        Self {
            ctrl: false,
            shift: false,
            alt: false,
        }
    }
    pub fn ctrl() -> Self {
        Self {
            ctrl: true,
            shift: false,
            alt: false,
        }
    }
    pub fn shift() -> Self {
        Self {
            ctrl: false,
            shift: true,
            alt: false,
        }
    }
    pub fn alt() -> Self {
        Self {
            ctrl: false,
            shift: false,
            alt: true,
        }
    }
    pub fn ctrl_shift() -> Self {
        Self {
            ctrl: true,
            shift: true,
            alt: false,
        }
    }
    pub fn ctrl_alt() -> Self {
        Self {
            ctrl: true,
            shift: false,
            alt: true,
        }
    }
    pub fn ctrl_shift_alt() -> Self {
        Self {
            ctrl: true,
            shift: true,
            alt: true,
        }
    }
}
