//! Errors a client is told about.

/// `code` is an `err.*` i18n key; `params` fill its placeholders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionError {
    pub code: &'static str,
    pub params: Vec<(&'static str, String)>,
}

pub type ActionResult<T> = Result<T, ActionError>;

pub fn err(code: &'static str) -> ActionError {
    ActionError {
        code,
        params: Vec::new(),
    }
}
