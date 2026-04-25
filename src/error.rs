use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Rslang(rslang::Error),
    MissingTop(String),
    Unsupported(String),
    UnknownSignal(String),
    InvalidLiteral(String),
    Width(String),
}

impl Error {
    pub(crate) fn unsupported(message: impl Into<String>) -> Self {
        Self::Unsupported(message.into())
    }

    pub(crate) fn width(message: impl Into<String>) -> Self {
        Self::Width(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rslang(err) => write!(f, "{err}"),
            Self::MissingTop(top) => write!(f, "top module `{top}` was not found"),
            Self::Unsupported(message) => write!(f, "unsupported construct: {message}"),
            Self::UnknownSignal(signal) => write!(f, "unknown signal `{signal}`"),
            Self::InvalidLiteral(literal) => write!(f, "invalid SystemVerilog literal `{literal}`"),
            Self::Width(message) => write!(f, "width error: {message}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Rslang(err) => Some(err),
            _ => None,
        }
    }
}

impl From<rslang::Error> for Error {
    fn from(value: rslang::Error) -> Self {
        Self::Rslang(value)
    }
}
