use bytes::Bytes;

/// The bytes of a file, or their number when only the database holds them.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Here(Bytes),
    Saved(u64),
}

impl Content {
    pub fn size(&self) -> u64 {
        match self {
            Self::Here(bytes) => bytes.len() as u64,
            Self::Saved(size) => *size,
        }
    }

    pub fn here(&self) -> Option<&Bytes> {
        match self {
            Self::Here(bytes) => Some(bytes),
            Self::Saved(_) => None,
        }
    }
}

impl From<Bytes> for Content {
    fn from(bytes: Bytes) -> Self {
        Self::Here(bytes)
    }
}

/// Where the database keeps a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Task { cluster: String, task: u64, output: bool, name: String },
    Module { cluster: String, sha: String },
}
