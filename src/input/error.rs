//! Typed errors for the input action pipeline.
//!
//! Each category module returns its own error type so the single log point in
//! `action::execute` carries domain context. Engine errors carry the
//! message from IronCalc.

use thiserror::Error;

#[derive(Debug, Error)]
#[error("This command requires one selection area. Select one range and try again.")]
pub struct SingleAreaRequired;

/// Error from a navigation mutation (sheet switch).
#[derive(Debug, Error)]
pub enum NavError {
    #[error("navigation: {0}")]
    Engine(String),
}

impl From<String> for NavError {
    fn from(s: String) -> Self {
        Self::Engine(s)
    }
}

/// Error from committing a cell edit to the model.
#[derive(Debug, Error)]
pub enum EditError {
    #[error(transparent)]
    Selection(#[from] SingleAreaRequired),
    #[error("edit: {0}")]
    Engine(String),
}

impl From<String> for EditError {
    fn from(s: String) -> Self {
        Self::Engine(s)
    }
}

/// Error from a formatting mutation (bold, color, font size, etc.).
#[derive(Debug, Error)]
pub enum FormatError {
    #[error(transparent)]
    Selection(#[from] SingleAreaRequired),
    #[error("format: {0}")]
    Engine(String),
}
// ironcalc returns `Result<(), String>` - `From<String>` lets `?` convert directly.
impl From<String> for FormatError {
    fn from(s: String) -> Self {
        Self::Engine(s)
    }
}

/// Error from a structural mutation (delete, insert rows/cols, undo/redo).
#[derive(Debug, Error)]
pub enum StructError {
    #[error(transparent)]
    Selection(#[from] SingleAreaRequired),
    #[error("structure: {0}")]
    Engine(String),
}

impl From<String> for StructError {
    fn from(s: String) -> Self {
        Self::Engine(s)
    }
}

/// Error from a sheet-level operation (select, add, delete, hide, rename, color).
#[derive(Debug, Error)]
pub enum SheetError {
    #[error("sheet: {0}")]
    Engine(String),
}

/// Error from a hyperlink action (set, delete, follow).
///
/// Both variants render the message verbatim: `Engine` is the engine string,
/// and `Refused` is a host-authored, user-facing explanation.
#[derive(Debug, Error)]
pub enum LinkError {
    #[error(transparent)]
    Selection(#[from] SingleAreaRequired),
    #[error("{0}")]
    Engine(String),
    #[error("{0}")]
    Refused(String),
}

impl From<String> for LinkError {
    fn from(s: String) -> Self {
        Self::Engine(s)
    }
}

impl From<String> for SheetError {
    fn from(s: String) -> Self {
        Self::Engine(s)
    }
}
