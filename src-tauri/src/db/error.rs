use thiserror::Error;

#[derive(Debug, Error)]
pub enum DbError {
    #[error(
        "Database schema version {found} is newer than supported version {supported}; upgrade Kyaru to open this database"
    )]
    SchemaVersionTooNew { found: u32, supported: u32 },

    #[error("Not found: {0}")]
    NotFound(String),

    #[error("Duplicate identity: {0}")]
    DuplicateIdentity(String),

    #[error("Conflict: {0}")]
    Conflict(String),

    #[error("Validation error: {0}")]
    Validation(String),

    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("Database writer channel closed")]
    ChannelClosed,

    #[error("Database writer job panicked")]
    WriterPanicked,

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl serde::Serialize for DbError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}
