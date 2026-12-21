mod compose;
mod config;
mod lines;
pub(crate) mod nodes;
pub(crate) mod plan;
pub(crate) mod request;
pub(crate) mod source;

#[cfg(test)]
mod tests;

use crate::error::IdenteditError;

pub(crate) fn invalid(message: impl Into<String>) -> IdenteditError {
    IdenteditError::InvalidRequest {
        message: message.into(),
    }
}
