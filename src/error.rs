use thiserror::Error;

/// Errors that can occur during BBF file operations
///
/// Represents all possible error conditions when reading, writing, or validating BBF files.
/// Uses thiserror for automatic error trait implementations.
#[derive(Debug, Error)]
pub enum BbfError {
    /// I/O operation failed
    ///
    /// Wraps standard io errors from file operations
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// File doesn't have the BBF3 magic number
    ///
    /// Indicates the file is not a valid BBF format file
    #[error("Invalid magic number (expected BBF3)")]
    InvalidMagic,

    /// File is too small to contain a valid BBF structure
    ///
    /// File must be at least large enough for header and footer
    #[error("File too small to be a valid BBF file")]
    FileTooSmall,

    /// An offset value points outside the file bounds
    #[error("Invalid offset: {description}")]
    InvalidOffset {
        /// a description of which offset is invalid
        description: String,
    },

    /// Computed hash does not match stored hash
    ///
    /// Indicates file corruption or tampering
    #[error("Hash mismatch detected - file may be corrupted")]
    HashMismatch,

    /// String pool contains invalid UTF-8 sequences
    ///
    /// All strings in the pool must be valid UTF-8
    #[error("Invalid UTF-8 in string pool")]
    InvalidUtf8,

    /// Arithmetic operation resulted in integer overflow
    #[error("Integer overflow in calculation: {description}")]
    IntegerOverflow {
        /// a description of the error
        description: String,
    },

    /// A reserved field contained non-zero value
    #[error("Reserved field validation failed: {description}")]
    ReservedFieldNonZero {
        /// a description of the error
        description: String,
    },

    /// Alignment exponent exceeds the maximum allowed value
    #[error("Alignment exponent {exponent} exceeds maximum allowed value of 16")]
    AlignmentTooLarge {
        /// the exponent that exceeded 16
        exponent: u8,
    },

    /// Buffered writer failed to flush
    ///
    /// Wraps errors when extracting inner file from BufWriter
    #[error("{0}")]
    BufWriter(#[from] std::io::IntoInnerError<std::io::BufWriter<std::fs::File>>),

    /// Other miscellaneous error
    #[error("{message}")]
    Other {
        /// the error message
        message: String,
    },

    /// A generic error
    #[error(transparent)]
    Generic(#[from] Box<dyn std::error::Error + Send + Sync>),
}

impl From<String> for BbfError {
    fn from(value: String) -> Self {
        Self::Other { message: value }
    }
}

unsafe impl Send for BbfError {}
unsafe impl Sync for BbfError {}

/// Result type using BbfError
///
/// Standard result type for all BBF operations
pub type Result<T> = std::result::Result<T, BbfError>;

#[cfg(test)]
mod tests {
    #![allow(unused, clippy::missing_panics_doc)]
    use {super::*, assert2::check as assert};

    #[test]
    fn test_bbferror_from_string() {
        let err = BbfError::from("something went wrong".to_string());
        assert!(matches!(err, BbfError::Other { message } if message == "something went wrong"));
    }

    #[test]
    fn test_bbferror_from_io_error() {
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "file not found");
        let err = BbfError::from(io_err);
        assert!(matches!(err, BbfError::Io(_)));
    }

    #[test]
    fn test_bbferror_display_messages() {
        let err = BbfError::InvalidMagic;
        assert!(format!("{err}").contains("Invalid magic number"));

        let err = BbfError::FileTooSmall;
        assert!(format!("{err}").contains("File too small"));

        let err = BbfError::HashMismatch;
        assert!(format!("{err}").contains("Hash mismatch"));

        let err = BbfError::InvalidUtf8;
        assert!(format!("{err}").contains("Invalid UTF-8"));

        let err = BbfError::AlignmentTooLarge { exponent: 20 };
        let msg = format!("{err}");
        assert!(msg.contains("20"));
        assert!(msg.contains("16"));
    }

    #[test]
    fn test_bbferror_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<BbfError>();
    }

    #[test]
    fn test_bbferror_invalid_offset_contains_description() {
        let err = BbfError::InvalidOffset {
            description: "footer at byte 9999".to_string(),
        };
        let msg = format!("{err}");
        assert!(msg.contains("footer at byte 9999"));
    }
}
