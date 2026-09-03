pub mod fuse;

pub type Result<T> = std::result::Result<T, HdError>;
#[derive(Debug, thiserror::Error)]
pub enum HdError { #[error("I/O error: {0}")] Io(#[from] std::io::Error), #[error("unsupported: {0}")] Unsupported(String) }
