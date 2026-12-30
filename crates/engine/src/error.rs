use std::error::Error;
use std::fmt::{self, Display};

/// `EngineError` is the fallible error type returned by engine session operations
///
/// @type
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineError {
    HashUnsupported,
    HashSizeOutOfRange(usize),
    HashChangeDuringGame,
    ZeroNodeBudget,
    NodeBudgetUnsupported,
    Message(String),
}

impl EngineError {
    /// new creates an engine error from the given message
    ///
    /// @param: message - human-readable error description
    /// @return: new engine error
    pub fn new(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }
}

impl Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HashUnsupported => f.write_str("Hash is unsupported"),
            Self::HashSizeOutOfRange(size) => {
                write!(f, "Hash must be between 1 and 4096 MiB, received {size}")
            }
            Self::HashChangeDuringGame => f.write_str("send ucinewgame before changing Hash"),
            Self::ZeroNodeBudget => f.write_str("node budget must be positive, received 0"),
            Self::NodeBudgetUnsupported => f.write_str("node budgets are unsupported"),
            Self::Message(message) => f.write_str(message),
        }
    }
}

impl Error for EngineError {}

impl From<String> for EngineError {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

impl From<&str> for EngineError {
    fn from(message: &str) -> Self {
        Self::Message(message.to_owned())
    }
}
