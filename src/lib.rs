pub mod arena;
pub mod matcher;
pub mod merger;

use thiserror::Error;

pub const MAX_INPUT_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum MergeError {
    #[error("merge input is {actual} bytes and exceeds the {MAX_INPUT_BYTES}-byte limit")]
    InputTooLarge { actual: usize },
    #[error("merge input has {actual} CST nodes and exceeds the {limit}-node limit")]
    TreeTooLarge { actual: usize, limit: usize },
    #[error("merge input is not UTF-8: {0}")]
    InvalidUtf8(#[from] std::str::Utf8Error),
    #[error("could not load tree-sitter grammar: {0}")]
    Grammar(#[from] tree_sitter::LanguageError),
    #[error("tree-sitter did not return a tree")]
    ParseCancelled,
    #[error("input contains too many CST nodes")]
    ArenaOverflow,
    #[error("CST byte range exceeds the supplied source buffer")]
    SourceRange,
}
