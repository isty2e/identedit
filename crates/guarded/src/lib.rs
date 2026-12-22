pub mod anchor;
mod cli;
mod compose;
pub mod config;
pub mod discovery;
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
pub mod symbols;
mod text;

#[cfg(test)]
mod tests;

pub use cli::{Command, InputSource};
use error::IdenteditError;
pub use text::{compile_scoped_regex, compose_move_text};

pub(crate) fn invalid(message: impl Into<String>) -> IdenteditError {
    IdenteditError::InvalidRequest {
        message: message.into(),
    }
}
