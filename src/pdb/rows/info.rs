//! The database info row of table 19 ([`ExportTable::History`](super::ExportTable::History),
//! ADR-022).

use super::super::{RawRow, defaults};
use crate::bytes::Writer;
use crate::encoding::{DeviceSqlString, devicesql};
use crate::error::{DecodeContext, DecodeError, DecodeErrorKind, EncodeError};

/// Length of the two string offset bytes after the date.
const OFFSETS_LEN: usize = 2;
const CTX_OFFSET: &str = "pdb database info string offset";

/// The one present row of table 19 (ADR-022): the database's track count and creation date.
/// The CDJ-2000NXS shows no INFO screen without it.
///
/// | bytes      | field         | meaning                                                |
/// |------------|---------------|--------------------------------------------------------|
/// | 0..2       | `subtype`     | 0x0280 on both fixtures                                |
/// | 2..4       | `index_shift` | 0x20 × the row's slot in its page's row index          |
/// | 4..8       | `track_count` | the number of tracks in the database                   |
/// | 8..12      | `unknown1`    | not understood; 0                                      |
/// | 12..       | `date`        | DeviceSQL string, `YYYY-MM-DD`                         |
/// | then 1     | offset        | `u8`, from the row start, of `unknown2`                |
/// | then 1     | offset        | `u8`, from the row start, of `unknown3`                |
/// | then       | `unknown2`    | DeviceSQL string, `"1000"` on both fixtures            |
/// | then       | `unknown3`    | DeviceSQL string, empty on both fixtures               |
///
/// The offsets are not stored: each names where its string starts, right after the
/// offsets and right after `unknown2`. The row ends after `unknown3`; rekordbox's rows lie
/// 40 bytes apart, zero-padded (see [`ExportRow::heap_footprint`]).
///
/// [`ExportRow::heap_footprint`]: super::ExportRow::heap_footprint
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DatabaseInfo {
    subtype: u16,
    index_shift: u16,
    track_count: u32,
    unknown1: u32,
    date: DeviceSqlString,
    unknown2: DeviceSqlString,
    unknown3: DeviceSqlString,
}

impl DatabaseInfo {
    /// Creates the row as rekordbox writes it.
    pub fn new(track_count: u32, date: &str) -> Self {
        Self {
            subtype: defaults::DATABASE_INFO_SUBTYPE,
            index_shift: 0,
            track_count,
            unknown1: defaults::DATABASE_INFO_UNKNOWN1,
            date: DeviceSqlString::new(date),
            unknown2: DeviceSqlString::new(defaults::DATABASE_INFO_UNKNOWN2),
            unknown3: DeviceSqlString::new(defaults::DATABASE_INFO_UNKNOWN3),
        }
    }

    /// Replaces `index_shift` (offset 2); the page writer sets it.
    #[must_use]
    pub(crate) fn with_index_shift(mut self, index_shift: u16) -> Self {
        self.index_shift = index_shift;
        self
    }

    /// `subtype` (offset 0), as stored.
    pub fn subtype(&self) -> u16 {
        self.subtype
    }

    /// `index_shift` (offset 2), as stored.
    pub fn index_shift(&self) -> u16 {
        self.index_shift
    }

    /// The number of tracks in the database (offset 4).
    pub fn track_count(&self) -> u32 {
        self.track_count
    }

    /// `unknown1` (offset 8), not understood; 0 on both fixtures.
    pub fn unknown1(&self) -> u32 {
        self.unknown1
    }

    /// The date the database was created, `YYYY-MM-DD` (offset 12).
    pub fn date(&self) -> &DeviceSqlString {
        &self.date
    }

    /// The second string, not understood; `"1000"` on both fixtures.
    pub fn unknown2(&self) -> &DeviceSqlString {
        &self.unknown2
    }

    /// The third string, not understood; empty on both fixtures.
    pub fn unknown3(&self) -> &DeviceSqlString {
        &self.unknown3
    }

    /// Decodes a database info row.
    ///
    /// # Errors
    ///
    /// Errors are at absolute offsets: [`UnexpectedEof`] where the row is cut off,
    /// [`InvalidValue`] at a string offset that is not where its string starts (right
    /// after the offsets, and right after the second string), and the string decoder's
    /// errors.
    ///
    /// [`UnexpectedEof`]: crate::DecodeErrorKind::UnexpectedEof
    /// [`InvalidValue`]: crate::DecodeErrorKind::InvalidValue
    pub fn decode(row: &RawRow<'_>) -> Result<Self, DecodeError> {
        let mut r = row.reader();
        let row_at = r.position();
        let subtype = r.u16_le().context("pdb database info subtype")?;
        let index_shift = r.u16_le().context("pdb database info index_shift")?;
        let track_count = r.u32_le().context("pdb database info track_count")?;
        let unknown1 = r.u32_le().context("pdb database info unknown1")?;
        let date = devicesql::decode(&mut r)?;
        let offsets_at = r.position();
        let second = r.u8().context(CTX_OFFSET)?;
        let third = r.u8().context(CTX_OFFSET)?;
        // Each offset must name where its string starts, so the row re-encodes exactly.
        let check = |at: u64, offset: u8, expected: u64| {
            if row_at.saturating_add(u64::from(offset)) == expected {
                Ok(())
            } else {
                Err(DecodeError::new(
                    at,
                    CTX_OFFSET,
                    DecodeErrorKind::InvalidValue,
                ))
            }
        };
        check(offsets_at, second, r.position())?;
        let unknown2 = devicesql::decode(&mut r)?;
        check(offsets_at.saturating_add(1), third, r.position())?;
        let unknown3 = devicesql::decode(&mut r)?;
        Ok(Self {
            subtype,
            index_shift,
            track_count,
            unknown1,
            date,
            unknown2,
            unknown3,
        })
    }

    /// Encodes the row: the row's bytes.
    ///
    /// # Errors
    ///
    /// Not yet.
    pub fn encode(&self) -> Result<Vec<u8>, EncodeError> {
        let mut w = Writer::new();
        w.u16_le(self.subtype);
        w.u16_le(self.index_shift);
        w.u32_le(self.track_count);
        w.u32_le(self.unknown1);
        self.date.encode(&mut w)?;
        let second = w.position().saturating_add(OFFSETS_LEN);
        let third = second.saturating_add(self.unknown2.encoded_len());
        for offset in [second, third] {
            w.u8(
                u8::try_from(offset).map_err(|_| EncodeError::LengthOverflow {
                    context: CTX_OFFSET,
                })?,
            );
        }
        self.unknown2.encode(&mut w)?;
        self.unknown3.encode(&mut w)?;
        Ok(w.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::super::testutil::{AT, raw};
    use super::*;

    /// rekordbox-hw1's present table 19 row: slot 6, 6 tracks, "2026-11-19", "1000", "",
    /// zero padding to 40 bytes.
    const HW1: [u8; 40] = [
        0x80, 0x02, 0xc0, 0x00, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x17, b'2', b'0',
        b'2', b'6', b'-', b'1', b'1', b'-', b'1', b'9', 0x19, 0x1e, 0x0b, b'1', b'0', b'0', b'0',
        0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];

    /// Where the row's last string ends; the rest is padding, which belongs to the page.
    const ROW_END: usize = 31;

    #[test]
    fn the_builder_gives_rekordbox_row() {
        let row = DatabaseInfo::new(6, "2026-11-19").with_index_shift(0xc0);
        assert_eq!(row.encode().unwrap(), HW1[..ROW_END]);
    }

    #[test]
    fn rekordbox_row_decodes_and_re_encodes() {
        let row = DatabaseInfo::decode(&raw(&HW1)).unwrap();
        assert_eq!((row.track_count(), row.date().as_str()), (6, "2026-11-19"));
        assert_eq!(
            (row.subtype(), row.index_shift(), row.unknown1()),
            (0x280, 0xc0, 0)
        );
        assert_eq!(row.unknown2().as_str(), "1000");
        assert_eq!(row.unknown3().as_str(), "");
        assert_eq!(row.encode().unwrap(), HW1[..ROW_END]);
        assert_eq!(
            row,
            DatabaseInfo::new(6, "2026-11-19").with_index_shift(0xc0)
        );
    }

    #[test]
    fn a_string_offset_that_is_not_where_the_string_lies_is_invalid() {
        let mut bytes = HW1;
        bytes[23] = 0x1a;
        let e = DatabaseInfo::decode(&raw(&bytes)).unwrap_err();
        assert_eq!(
            (e.offset, e.context, e.kind),
            (AT + 23, CTX_OFFSET, DecodeErrorKind::InvalidValue)
        );
        let mut bytes = HW1;
        bytes[24] = 0x1d;
        let e = DatabaseInfo::decode(&raw(&bytes)).unwrap_err();
        assert_eq!((e.offset, e.context), (AT + 24, CTX_OFFSET));
    }

    #[test]
    fn a_truncated_row_is_eof_at_the_field() {
        let e = DatabaseInfo::decode(&raw(&HW1[..6])).unwrap_err();
        assert_eq!(
            (e.offset, e.context),
            (AT + 4, "pdb database info track_count")
        );
        let e = DatabaseInfo::decode(&raw(&HW1[..23])).unwrap_err();
        assert_eq!((e.offset, e.context), (AT + 23, CTX_OFFSET));
        assert!(DatabaseInfo::decode(&raw(&HW1[..28])).is_err());
    }

    #[test]
    fn a_date_too_long_for_the_offset_bytes_fails_to_encode() {
        let row = DatabaseInfo::new(1, &"x".repeat(250));
        assert_eq!(
            row.encode(),
            Err(EncodeError::LengthOverflow {
                context: CTX_OFFSET
            })
        );
    }
}
