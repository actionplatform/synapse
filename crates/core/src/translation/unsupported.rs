#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    Unsupported(String),
    Broken { message: String, line: Option<usize>, column: Option<usize> },
}

pub type Result<T> = std::result::Result<T, Failure>;

impl Failure {
    pub fn broken(message: impl Into<String>) -> Self {
        Failure::Broken {
            message: message.into(),
            line: None,
            column: None,
        }
    }

    pub fn at(message: impl Into<String>, line: usize) -> Self {
        Failure::Broken {
            message: message.into(),
            line: Some(line),
            column: None,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Failure::Unsupported(message) | Failure::Broken { message, .. } => message,
        }
    }
}

pub fn refuse<T>(message: impl Into<String>) -> Result<T> {
    Err(Failure::Unsupported(message.into()))
}

pub fn unsupported(failure: Failure) -> Result<String> {
    match failure {
        Failure::Unsupported(message) => Ok(message),
        broken => Err(broken),
    }
}
