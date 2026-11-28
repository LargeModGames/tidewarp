//! The EEL expression language that preset equations are written in.

use std::fmt;

mod eval;
mod lexer;
mod parser;

pub(crate) use eval::{Context, Globals, Pool, Program, Rng, salvage};

/// A syntax error in preset equation code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EelError {
    pub(crate) message: String,
    /// Byte offset into the source text.
    pub(crate) offset: usize,
}

impl EelError {
    fn new(message: impl Into<String>, offset: usize) -> EelError {
        EelError {
            message: message.into(),
            offset,
        }
    }
}

impl fmt::Display for EelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.message, self.offset)
    }
}
