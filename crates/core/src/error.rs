use thiserror::Error;

/// Errors shared across crates. Each crate maps its own failures into one
/// of these, so the UI gets a short, stable error kind plus a message.
#[derive(Debug, Error)]
pub enum Error {
    #[error("database error: {0}")]
    Database(String),

    #[error("secret store error: {0}")]
    Vault(String),

    #[error("mail server error: {0}")]
    Mail(String),

    #[error("AI provider error: {0}")]
    Ai(String),

    #[error("invalid input: {0}")]
    Invalid(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
