mod anchor;
mod checksum;
mod cli;
mod compose;
mod config;
mod discovery;
mod error;
mod error_response;
mod execute;
mod lines;
mod nodes;
mod plan;
mod provider;
mod request;
mod source;
mod structure;
mod text;

#[cfg(test)]
mod tests;

pub use cli::{Command, Output};
use error::IdenteditError;

pub(crate) fn invalid(message: impl Into<String>) -> IdenteditError {
    IdenteditError::InvalidRequest {
        message: message.into(),
    }
}
