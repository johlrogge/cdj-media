//! Error types for decoding and encoding Pioneer media.
//!
//! Decoding errors carry the absolute byte offset where the failing read started, so a
//! problem in a large `export.pdb` or ANLZ file can be located with a hex viewer.

use thiserror::Error as ThisError;

use crate::pdb::ext::ExtDangling;
use crate::pdb::model::Dangling;

/// Any error produced by this crate.
#[derive(Debug, ThisError)]
#[non_exhaustive]
pub enum Error {
    /// The input bytes could not be decoded.
    #[error(transparent)]
    Decode(#[from] DecodeError),
    /// A value could not be encoded.
    #[error(transparent)]
    Encode(#[from] EncodeError),
    /// Reading or writing a file failed. The underlying error is the
    /// [`source`](std::error::Error::source), so it is not repeated in the message.
    #[error("I/O error")]
    Io(#[from] std::io::Error),
    /// A file of a stick could not be read (ADR-024).
    #[error(transparent)]
    Read(#[from] ReadError),
}

/// Failure to read a file of a stick through a [`StickSource`](crate::stick::StickSource)
/// (ADR-024): it names the stick path it concerns.
#[derive(Debug)]
#[non_exhaustive]
pub struct ReadError {
    /// The stick path of the file, as the stick names it.
    pub path: String,
    /// What went wrong.
    pub kind: ReadErrorKind,
}

impl ReadError {
    /// A read error of `kind` at `path`.
    pub(crate) fn new(path: impl Into<String>, kind: ReadErrorKind) -> Self {
        Self {
            path: path.into(),
            kind,
        }
    }
}

impl std::fmt::Display for ReadError {
    /// `{path}: {kind}`; the kind's underlying error is the
    /// [`source`](std::error::Error::source), so it is not repeated.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.kind)
    }
}

impl std::error::Error for ReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        std::error::Error::source(&self.kind)
    }
}

/// The kind of a [`ReadError`].
#[derive(Debug, ThisError)]
#[non_exhaustive]
pub enum ReadErrorKind {
    /// The file is referenced but the stick doesn't have it.
    #[error("missing")]
    Missing,
    /// The source failed to read the file.
    #[error("I/O error")]
    Io(#[source] std::io::Error),
    /// The file's bytes don't decode.
    #[error("does not decode")]
    Decode(#[source] DecodeError),
    /// The path the stick names is not a valid stick path.
    #[error("not a valid stick path")]
    BadPath(#[source] crate::layout::PathError),
    /// The file is there and decodes, but belongs to another track: an analysis file whose
    /// `PPTH` names another audio file.
    #[error("belongs to another track")]
    OtherTrack,
}

/// Failure to decode bytes, located at an absolute byte offset in the input.
#[derive(Debug, Clone, PartialEq, Eq, ThisError)]
#[error("{context} at offset {offset:#x}: {kind}")]
#[non_exhaustive]
pub struct DecodeError {
    /// Absolute offset in the input where the failing read started.
    pub offset: u64,
    /// What was being decoded when the failure happened.
    pub context: &'static str,
    /// What went wrong.
    pub kind: DecodeErrorKind,
}

impl DecodeError {
    /// Creates a decode error at `offset`.
    pub(crate) fn new(offset: u64, context: &'static str, kind: DecodeErrorKind) -> Self {
        Self {
            offset,
            context,
            kind,
        }
    }
}

/// Names what was being decoded when a read failed, e.g. `.context("PQTZ entry count")`.
///
/// Primitive reads report their own method name (`"u32_be"`) as context. Codecs replace
/// it with the field they were reading. The offset and kind are kept.
pub(crate) trait DecodeContext<T> {
    /// Replaces the context of an error; leaves `Ok` untouched.
    fn context(self, context: &'static str) -> Result<T, DecodeError>;
}

impl<T> DecodeContext<T> for Result<T, DecodeError> {
    fn context(self, context: &'static str) -> Result<T, DecodeError> {
        self.map_err(|err| DecodeError { context, ..err })
    }
}

/// The kind of a [`DecodeError`].
#[derive(Debug, Clone, PartialEq, Eq, ThisError)]
#[non_exhaustive]
pub enum DecodeErrorKind {
    /// The input ended before a read could complete.
    #[error("unexpected end of data: needed {needed} bytes, {available} available")]
    #[non_exhaustive]
    UnexpectedEof {
        /// Bytes the read needed.
        needed: usize,
        /// Bytes that were left in the input.
        available: usize,
    },
    /// A four-byte magic tag did not match.
    #[error(
        "bad magic: expected \"{}\", found \"{}\"",
        .expected.escape_ascii(),
        .found.escape_ascii()
    )]
    #[non_exhaustive]
    BadMagic {
        /// The magic that was expected.
        expected: [u8; 4],
        /// The bytes that were found instead.
        found: [u8; 4],
    },
    /// A declared length disagrees with the actual length.
    #[error("length mismatch: declared {declared}, actual {actual}")]
    #[non_exhaustive]
    LengthMismatch {
        /// The length the input declared.
        declared: u64,
        /// The length that was actually available or computed.
        actual: u64,
    },
    /// A value is not valid at this position.
    #[error("invalid value")]
    InvalidValue,
    /// A table's page chain leads back to a page it has already visited before reaching
    /// the table's last page.
    #[error("page chain cycles back to page {page}")]
    #[non_exhaustive]
    PageChainCycle {
        /// The page visited a second time.
        page: u32,
    },
    /// A row has the same id as an earlier row of its table.
    #[error("duplicate id {id}")]
    #[non_exhaustive]
    DuplicateId {
        /// The id both rows have.
        id: u32,
    },
}

/// Failure to encode a value into bytes.
#[derive(Debug, Clone, PartialEq, Eq, ThisError)]
#[non_exhaustive]
pub enum EncodeError {
    /// A value does not fit the field it is written to.
    #[error("value out of range: {context}")]
    ValueOutOfRange {
        /// The field being encoded.
        context: &'static str,
    },
    /// A length or offset does not fit the field it is written to.
    #[error("length overflow: {context}")]
    LengthOverflow {
        /// The field being encoded.
        context: &'static str,
    },
    /// A record of the database being written names a record it doesn't have, which a
    /// written file must not (ADR-009).
    #[error("dangling reference: {0}")]
    DanglingReference(Dangling),
    /// A record of the `exportExt.pdb` being written names a record it doesn't have, which
    /// a written file must not (ADR-023).
    #[error("dangling reference: {0}")]
    ExtDanglingReference(ExtDangling),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_error_message_includes_hex_offset() {
        let err = DecodeError::new(
            0x1234,
            "page header",
            DecodeErrorKind::UnexpectedEof {
                needed: 4,
                available: 2,
            },
        );
        assert_eq!(
            err.to_string(),
            "page header at offset 0x1234: unexpected end of data: needed 4 bytes, 2 available"
        );
    }

    #[test]
    fn bad_magic_message_shows_both_tags() {
        let err = DecodeError::new(
            0x10,
            "anlz header",
            DecodeErrorKind::BadMagic {
                expected: *b"PMAI",
                found: [b'P', b'M', 0x00, 0xff],
            },
        );
        assert_eq!(
            err.to_string(),
            "anlz header at offset 0x10: bad magic: expected \"PMAI\", found \"PM\\x00\\xff\""
        );
    }

    #[test]
    fn top_level_error_wraps_decode_transparently() {
        let decode = DecodeError::new(0x0, "x", DecodeErrorKind::InvalidValue);
        let err = Error::from(decode.clone());
        assert_eq!(err.to_string(), decode.to_string());
    }

    #[test]
    fn io_error_message_does_not_repeat_its_source() {
        use std::error::Error as _;

        let io = std::io::Error::other("disk on fire");
        let err = Error::from(io);
        assert_eq!(err.to_string(), "I/O error");
        let source = err.source().expect("io error is the source");
        assert_eq!(source.to_string(), "disk on fire");
    }

    #[test]
    fn context_replaces_context_and_keeps_offset_and_kind() {
        let kind = DecodeErrorKind::LengthMismatch {
            declared: 8,
            actual: 4,
        };
        let result: Result<(), DecodeError> = Err(DecodeError::new(0x42, "u32_be", kind.clone()));
        let err = result.context("PQTZ entry count").unwrap_err();
        assert_eq!(err.offset, 0x42);
        assert_eq!(err.context, "PQTZ entry count");
        assert_eq!(err.kind, kind);
    }

    #[test]
    fn context_leaves_ok_untouched() {
        let result: Result<u8, DecodeError> = Ok(7);
        assert_eq!(result.context("anything"), Ok(7));
    }

    #[test]
    fn duplicate_id_message_shows_the_id() {
        let err = DecodeError::new(
            0x1048,
            "pdb track id",
            DecodeErrorKind::DuplicateId { id: 8 },
        );
        assert_eq!(
            err.to_string(),
            "pdb track id at offset 0x1048: duplicate id 8"
        );
    }

    #[test]
    fn read_error_message_names_the_path_and_the_source_is_not_repeated() {
        use std::error::Error as _;

        let missing = ReadError::new("/PIONEER/rekordbox/export.pdb", ReadErrorKind::Missing);
        assert_eq!(
            missing.to_string(),
            "/PIONEER/rekordbox/export.pdb: missing"
        );
        assert!(missing.source().is_none());
        let io = ReadError::new(
            "/PIONEER/x",
            ReadErrorKind::Io(std::io::Error::other("disk on fire")),
        );
        assert_eq!(io.to_string(), "/PIONEER/x: I/O error");
        assert_eq!(io.source().unwrap().to_string(), "disk on fire");
        let decode = DecodeError::new(0x10, "x", DecodeErrorKind::InvalidValue);
        let err = ReadError::new("/a", ReadErrorKind::Decode(decode.clone()));
        assert_eq!(err.to_string(), "/a: does not decode");
        assert_eq!(err.source().unwrap().to_string(), decode.to_string());
        let bad = ReadError::new(
            "a",
            ReadErrorKind::BadPath(crate::layout::PathError::NotAbsolute),
        );
        assert_eq!(bad.to_string(), "a: not a valid stick path");
        assert_eq!(Error::from(bad).to_string(), "a: not a valid stick path");
    }

    #[test]
    fn encode_error_messages_name_the_field() {
        let err = EncodeError::LengthOverflow {
            context: "tag length",
        };
        assert_eq!(err.to_string(), "length overflow: tag length");
        let err = EncodeError::ValueOutOfRange { context: "tempo" };
        assert_eq!(err.to_string(), "value out of range: tempo");
    }
}
