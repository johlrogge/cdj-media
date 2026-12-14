//! Typed rows of `exportExt.pdb`'s tables 3 and 4 (ADR-023).

use super::super::defaults::{
    EXT_CATEGORY_FLAGS, EXT_LINK_UNKNOWN1, EXT_LINK_UNKNOWN2, EXT_TAG_FLAGS, EXT_TAG_SUBTYPE,
    EXT_TAG_UNKNOWN1, EXT_TAG_UNKNOWN2, EXT_TAG_UNKNOWN3, EXT_TAG_UNKNOWN4,
};
use super::super::rows::read_id;
use super::super::{RawRow, TagId, TrackId};
use crate::bytes::Writer;
use crate::encoding::{DeviceSqlString, devicesql};
use crate::error::{DecodeContext, DecodeError, DecodeErrorKind, EncodeError};

/// Length of a tag row's fixed part, up to and including the two string offsets: where the
/// name starts.
const TAG_FIXED_LEN: usize = 31;
const CTX_TAG_OFFSET: &str = "pdb ext tag string offset";
/// The byte of `flags` that is 1 for a category.
const CATEGORY_FLAG_BYTE: usize = 3;
/// What a tag row takes in the heap after its rounded-up length.
const TAG_TRAILER: usize = 8;

/// Whether a [`TagRow`] is a category or a tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TagKind {
    /// A category of tags: byte 27 of the row (the last byte of `flags`) is 1.
    Category,
    /// A tag, in a category: any other value of byte 27.
    Tag,
}

/// A My Tag or a My Tag category: a row of [`ExtTable::Tags`](super::ExtTable) (table 3).
///
/// | bytes  | field         | meaning                                                  |
/// |--------|---------------|----------------------------------------------------------|
/// | 0..2   | `subtype`     | 0x0680 in rekordbox's rows                               |
/// | 2..4   | `index_shift` | 0x20 × the row's slot, as in `export.pdb`                |
/// | 4..8   | `unknown1`    | not understood; 0 in rekordbox's rows                    |
/// | 8..12  | `unknown2`    | not understood; 0 in rekordbox's rows                    |
/// | 12..16 | `category`    | a tag's category; 0 for a category                       |
/// | 16..20 | `position`    | the order within the category, or among the categories   |
/// | 20..24 | `id`          | [`TagId`], never 0                                       |
/// | 24..28 | `flags`       | bytes `00 00 00 01` for a category, 0 for a tag          |
/// | 28     | `unknown3`    | not understood; 3 in rekordbox's rows                    |
/// | 29     | offset        | `u8`, from the row start, of `name`                      |
/// | 30     | offset        | `u8`, from the row start, of `unknown4`                  |
/// | 31..   | `name`        | DeviceSQL string                                         |
/// | then   | `unknown4`    | DeviceSQL string, empty in rekordbox's rows              |
///
/// The offsets are not stored: each names where its string starts, right after the
/// offsets and right after the name. The row ends after `unknown4`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TagRow {
    subtype: u16,
    index_shift: u16,
    unknown1: u32,
    unknown2: u32,
    category: Option<TagId>,
    position: u32,
    id: TagId,
    flags: u32,
    unknown3: u8,
    name: DeviceSqlString,
    unknown4: DeviceSqlString,
}

impl TagRow {
    /// A category row as rekordbox writes one (the defaults of `pdb::defaults`), with
    /// `index_shift` 0 until the page writer sets it.
    pub(crate) fn new_category(id: TagId, name: &str, position: u32) -> Self {
        Self::built(id, None, name, position, EXT_CATEGORY_FLAGS)
    }

    /// A tag row of `category` as rekordbox writes one, with `index_shift` 0 until the page
    /// writer sets it.
    pub(crate) fn new_tag(id: TagId, category: TagId, name: &str, position: u32) -> Self {
        Self::built(id, Some(category), name, position, EXT_TAG_FLAGS)
    }

    fn built(id: TagId, category: Option<TagId>, name: &str, position: u32, flags: u32) -> Self {
        Self {
            subtype: EXT_TAG_SUBTYPE,
            index_shift: 0,
            unknown1: EXT_TAG_UNKNOWN1,
            unknown2: EXT_TAG_UNKNOWN2,
            category,
            position,
            id,
            flags,
            unknown3: EXT_TAG_UNKNOWN3,
            name: DeviceSqlString::new(name),
            unknown4: DeviceSqlString::new(EXT_TAG_UNKNOWN4),
        }
    }

    /// The row with `index_shift` replaced.
    #[must_use]
    pub(crate) fn with_index_shift(mut self, index_shift: u16) -> Self {
        self.index_shift = index_shift;
        self
    }

    /// The heap bytes the row takes in a page laid out as rekordbox does: its length
    /// rounded up to a multiple of 4, plus 8, as between all 24 rows of a fresh export's
    /// table 3 page (ADR-023).
    ///
    /// # Errors
    ///
    /// The errors of [`encode`](Self::encode).
    pub(crate) fn heap_footprint(&self) -> Result<usize, EncodeError> {
        self.encode()?
            .len()
            .checked_next_multiple_of(4)
            .and_then(|len| len.checked_add(TAG_TRAILER))
            .ok_or(EncodeError::LengthOverflow {
                context: "pdb row heap footprint",
            })
    }

    /// `subtype` (offset 0), as stored.
    pub fn subtype(&self) -> u16 {
        self.subtype
    }

    /// `index_shift` (offset 2), as stored.
    pub fn index_shift(&self) -> u16 {
        self.index_shift
    }

    /// `unknown1` (offset 4), not understood.
    pub fn unknown1(&self) -> u32 {
        self.unknown1
    }

    /// `unknown2` (offset 8), not understood.
    pub fn unknown2(&self) -> u32 {
        self.unknown2
    }

    /// The category of a tag (offset 12); `None` for a field of 0, as in a category.
    pub fn category(&self) -> Option<TagId> {
        self.category
    }

    /// The order within the category, or among the categories (offset 16).
    pub fn position(&self) -> u32 {
        self.position
    }

    /// The row's id (offset 20).
    pub fn id(&self) -> TagId {
        self.id
    }

    /// `flags` (offset 24), as stored: 0x0100_0000 for rekordbox's categories, 0 for its
    /// tags.
    pub fn flags(&self) -> u32 {
        self.flags
    }

    /// Whether the row is a category or a tag, by byte 27: see [`TagKind`].
    pub fn kind(&self) -> TagKind {
        if self.flags.to_le_bytes()[CATEGORY_FLAG_BYTE] == 1 {
            TagKind::Category
        } else {
            TagKind::Tag
        }
    }

    /// `unknown3` (offset 28), not understood.
    pub fn unknown3(&self) -> u8 {
        self.unknown3
    }

    /// The name, with its stored form.
    pub fn name(&self) -> &DeviceSqlString {
        &self.name
    }

    /// The string after the name, not understood; empty in rekordbox's rows.
    pub fn unknown4(&self) -> &DeviceSqlString {
        &self.unknown4
    }

    /// Decodes a tag or category row.
    ///
    /// # Errors
    ///
    /// Errors are at absolute offsets: [`UnexpectedEof`] where the row is cut off,
    /// [`InvalidValue`] at an `id` of 0 and at a string offset that is not where its string
    /// starts (right after the offsets, and right after the name), and the string decoder's
    /// errors.
    ///
    /// [`UnexpectedEof`]: crate::DecodeErrorKind::UnexpectedEof
    /// [`InvalidValue`]: crate::DecodeErrorKind::InvalidValue
    pub fn decode(row: &RawRow<'_>) -> Result<Self, DecodeError> {
        let mut r = row.reader();
        let row_at = r.position();
        let subtype = r.u16_le().context("pdb ext tag subtype")?;
        let index_shift = r.u16_le().context("pdb ext tag index_shift")?;
        let unknown1 = r.u32_le().context("pdb ext tag unknown1")?;
        let unknown2 = r.u32_le().context("pdb ext tag unknown2")?;
        let category = TagId::new(r.u32_le().context("pdb ext tag category")?);
        let position = r.u32_le().context("pdb ext tag position")?;
        let id = read_id(&mut r, "pdb ext tag id", TagId::new)?;
        let flags = r.u32_le().context("pdb ext tag flags")?;
        let unknown3 = r.u8().context("pdb ext tag unknown3")?;
        let offsets_at = r.position();
        let name_offset = r.u8().context(CTX_TAG_OFFSET)?;
        let unknown4_offset = r.u8().context(CTX_TAG_OFFSET)?;
        // Each offset must name where its string starts, so the row re-encodes exactly.
        let check = |at: u64, offset: u8, expected: u64| {
            if row_at.saturating_add(u64::from(offset)) == expected {
                Ok(())
            } else {
                Err(DecodeError::new(
                    at,
                    CTX_TAG_OFFSET,
                    DecodeErrorKind::InvalidValue,
                ))
            }
        };
        check(offsets_at, name_offset, r.position())?;
        let name = devicesql::decode(&mut r)?;
        check(offsets_at.saturating_add(1), unknown4_offset, r.position())?;
        let unknown4 = devicesql::decode(&mut r)?;
        Ok(Self {
            subtype,
            index_shift,
            unknown1,
            unknown2,
            category,
            position,
            id,
            flags,
            unknown3,
            name,
            unknown4,
        })
    }

    /// Encodes the row: the row's bytes.
    ///
    /// # Errors
    ///
    /// [`EncodeError::LengthOverflow`] when a string offset does not fit its byte, or a
    /// string is too long for its form.
    pub fn encode(&self) -> Result<Vec<u8>, EncodeError> {
        let mut w = Writer::new();
        w.u16_le(self.subtype);
        w.u16_le(self.index_shift);
        w.u32_le(self.unknown1);
        w.u32_le(self.unknown2);
        w.u32_le(self.category.map_or(0, TagId::get));
        w.u32_le(self.position);
        w.u32_le(self.id.get());
        w.u32_le(self.flags);
        w.u8(self.unknown3);
        let unknown4_at = TAG_FIXED_LEN.saturating_add(self.name.encoded_len());
        for offset in [TAG_FIXED_LEN, unknown4_at] {
            w.u8(
                u8::try_from(offset).map_err(|_| EncodeError::LengthOverflow {
                    context: CTX_TAG_OFFSET,
                })?,
            );
        }
        self.name.encode(&mut w)?;
        self.unknown4.encode(&mut w)?;
        Ok(w.into_inner())
    }
}

/// A link between a tag and a track: a row of [`ExtTable::TrackTags`](super::ExtTable)
/// (table 4).
///
/// | bytes   | field      | meaning                                     |
/// |---------|------------|---------------------------------------------|
/// | 0..4    | `unknown1` | not understood; 0 in rekordbox's rows       |
/// | 4..8    | `track`    | an `export.pdb` [`TrackId`], never 0        |
/// | 8..12   | `tag`      | a table 3 [`TagId`], never 0                |
/// | 12..16  | `unknown2` | not understood; 3 in rekordbox's rows       |
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrackTagRow {
    unknown1: u32,
    track: TrackId,
    tag: TagId,
    unknown2: u32,
}

impl TrackTagRow {
    /// A link row as rekordbox writes one (the defaults of `pdb::defaults`).
    pub(crate) fn new(track: TrackId, tag: TagId) -> Self {
        Self {
            unknown1: EXT_LINK_UNKNOWN1,
            track,
            tag,
            unknown2: EXT_LINK_UNKNOWN2,
        }
    }

    /// `unknown1` (offset 0), not understood.
    pub fn unknown1(&self) -> u32 {
        self.unknown1
    }

    /// The tagged track (offset 4).
    pub fn track(&self) -> TrackId {
        self.track
    }

    /// The tag (offset 8).
    pub fn tag(&self) -> TagId {
        self.tag
    }

    /// `unknown2` (offset 12), not understood.
    pub fn unknown2(&self) -> u32 {
        self.unknown2
    }

    /// Decodes a link row.
    ///
    /// # Errors
    ///
    /// At absolute offsets: [`UnexpectedEof`](crate::DecodeErrorKind::UnexpectedEof) where
    /// the row is cut off, and [`InvalidValue`](crate::DecodeErrorKind::InvalidValue) at a
    /// track or tag of 0.
    pub fn decode(row: &RawRow<'_>) -> Result<Self, DecodeError> {
        let mut r = row.reader();
        let unknown1 = r.u32_le().context("pdb ext link unknown1")?;
        let track = read_id(&mut r, "pdb ext link track", TrackId::new)?;
        let tag = read_id(&mut r, "pdb ext link tag", TagId::new)?;
        let unknown2 = r.u32_le().context("pdb ext link unknown2")?;
        Ok(Self {
            unknown1,
            track,
            tag,
            unknown2,
        })
    }

    /// Encodes the row: its 16 bytes.
    ///
    /// # Errors
    ///
    /// None; the result matches the other row types.
    pub fn encode(&self) -> Result<Vec<u8>, EncodeError> {
        let mut w = Writer::new();
        w.u32_le(self.unknown1);
        w.u32_le(self.track.get());
        w.u32_le(self.tag.get());
        w.u32_le(self.unknown2);
        Ok(w.into_inner())
    }
}

/// Hand-built row bytes, independent of the encoder.
#[cfg(test)]
pub(super) mod testutil {
    /// A table 3 row as rekordbox lays one out, at slot 1: `category`, `position`, `id`, the
    /// flag byte 27, then `name` and an empty `unknown4` as encoded DeviceSQL strings. The
    /// name offset is 31 and the `unknown4` offset right after the name.
    pub(in super::super) fn tag_bytes(
        category: u32,
        position: u32,
        id: u32,
        flag: u8,
        name: &[u8],
    ) -> Vec<u8> {
        let mut bytes = vec![0x80, 0x06, 0x20, 0];
        for value in [0, 0, category, position, id] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&[0, 0, 0, flag, 3, 31, 31 + name.len() as u8]);
        bytes.extend_from_slice(name);
        bytes.push(0x03);
        bytes
    }

    /// A table 4 row as rekordbox writes one: track `track`, tag `tag`.
    pub(in super::super) fn link_bytes(track: u32, tag: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        for value in [0, track, tag, 3] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::rows::testutil::{AT, raw};
    use super::*;
    use crate::DecodeErrorKind;

    fn located(e: DecodeError) -> (u64, &'static str, DecodeErrorKind) {
        (e.offset, e.context, e.kind)
    }

    /// A link of track 6 to tag 0x8badf00d, as rekordbox writes one, then a byte of the
    /// next row.
    const LINK: [u8; 17] = [
        0, 0, 0, 0, 6, 0, 0, 0, 0x0d, 0xf0, 0xad, 0x8b, 3, 0, 0, 0, 0xee,
    ];

    #[test]
    fn the_link_helper_gives_rekordbox_row() {
        assert_eq!(testutil::link_bytes(6, 0x8bad_f00d), LINK[..16]);
    }

    #[test]
    fn a_link_row_is_four_u32s() {
        let row = TrackTagRow::decode(&raw(&LINK)).unwrap();
        assert_eq!(row.unknown1(), 0);
        assert_eq!(row.track(), TrackId::new(6).unwrap());
        assert_eq!(row.tag(), TagId::new(0x8bad_f00d).unwrap());
        assert_eq!(row.unknown2(), 3);
        assert_eq!(row.encode().unwrap(), LINK[..16]);
    }

    #[test]
    fn a_link_row_keeps_its_unknowns() {
        let mut bytes = LINK;
        bytes[0] = 0x11;
        bytes[15] = 0x22;
        let row = TrackTagRow::decode(&raw(&bytes)).unwrap();
        assert_eq!((row.unknown1(), row.unknown2()), (0x11, 0x2200_0003));
        assert_eq!(row.encode().unwrap(), bytes[..16]);
    }

    /// [`testutil::tag_bytes`], then a byte of the next row.
    fn tag_bytes(category: u32, position: u32, id: u32, flag: u8, name: &[u8]) -> Vec<u8> {
        let mut bytes = testutil::tag_bytes(category, position, id, flag, name);
        bytes.push(0xee);
        bytes
    }

    /// Category 2, "Vibe", at position 1.
    fn vibe() -> Vec<u8> {
        tag_bytes(0, 1, 2, 1, b"\x0bVibe")
    }

    fn decode_tag(bytes: &[u8]) -> TagRow {
        TagRow::decode(&raw(bytes)).unwrap()
    }

    fn tag_err(bytes: &[u8]) -> (u64, &'static str, DecodeErrorKind) {
        located(TagRow::decode(&raw(bytes)).unwrap_err())
    }

    #[test]
    fn a_category_row_decodes_and_re_encodes() {
        let bytes = vibe();
        let row = decode_tag(&bytes);
        assert_eq!((row.subtype(), row.index_shift()), (0x0680, 0x20));
        assert_eq!((row.unknown1(), row.unknown2()), (0, 0));
        assert_eq!(row.category(), None);
        assert_eq!(row.position(), 1);
        assert_eq!(row.id(), TagId::new(2).unwrap());
        assert_eq!(row.flags(), 0x0100_0000);
        assert_eq!(row.kind(), TagKind::Category);
        assert_eq!(row.unknown3(), 3);
        assert_eq!(row.name().as_str(), "Vibe");
        assert_eq!(row.unknown4().as_str(), "");
        assert_eq!(row.encode().unwrap(), bytes[..bytes.len() - 1]);
    }

    #[test]
    fn a_tag_row_names_its_category() {
        let bytes = tag_bytes(2, 5, 0x8bad_f00d, 0, b"\x0fDreamy");
        let row = decode_tag(&bytes);
        assert_eq!(row.category(), TagId::new(2));
        assert_eq!(row.position(), 5);
        assert_eq!(row.id(), TagId::new(0x8bad_f00d).unwrap());
        assert_eq!((row.flags(), row.kind()), (0, TagKind::Tag));
        assert_eq!(row.name().as_str(), "Dreamy");
        assert_eq!(row.encode().unwrap(), bytes[..bytes.len() - 1]);
    }

    #[test]
    fn a_tag_row_keeps_its_unknowns() {
        // "Ö" as UTF-16LE.
        let mut bytes = tag_bytes(0, 1, 2, 1, &[0x90, 6, 0, 0, 0xd6, 0]);
        bytes[0] = 0x81;
        bytes[4] = 0x11;
        bytes[8] = 0x22;
        bytes[24] = 0x44;
        bytes[28] = 7;
        // `unknown4` is "x".
        bytes.truncate(bytes.len() - 2);
        bytes.extend_from_slice(b"\x05x");
        let row = decode_tag(&bytes);
        assert_eq!(row.subtype(), 0x0681);
        assert_eq!((row.unknown1(), row.unknown2()), (0x11, 0x22));
        assert_eq!((row.flags(), row.kind()), (0x0100_0044, TagKind::Category));
        assert_eq!(row.unknown3(), 7);
        assert_eq!(row.name().as_str(), "Ö");
        assert_eq!(row.unknown4().as_str(), "x");
        assert_eq!(row.encode().unwrap(), bytes);
    }

    #[test]
    fn only_flag_byte_27_of_1_is_a_category() {
        for (flag, kind) in [(0, TagKind::Tag), (1, TagKind::Category), (2, TagKind::Tag)] {
            let row = decode_tag(&tag_bytes(2, 1, 9, flag, b"\x03"));
            assert_eq!(row.kind(), kind, "{flag}");
        }
    }

    #[test]
    fn tag_row_errors_are_at_the_field() {
        let mut bytes = vibe();
        bytes[20] = 0;
        assert_eq!(
            tag_err(&bytes),
            (AT + 20, "pdb ext tag id", DecodeErrorKind::InvalidValue)
        );
        let mut bytes = vibe();
        bytes[29] = 32;
        assert_eq!(
            tag_err(&bytes),
            (AT + 29, CTX_TAG_OFFSET, DecodeErrorKind::InvalidValue)
        );
        let mut bytes = vibe();
        bytes[30] = 35;
        assert_eq!(
            tag_err(&bytes),
            (AT + 30, CTX_TAG_OFFSET, DecodeErrorKind::InvalidValue)
        );
        let eof = |needed, available| DecodeErrorKind::UnexpectedEof { needed, available };
        let bytes = vibe();
        assert_eq!(
            tag_err(&bytes[..6]),
            (AT + 4, "pdb ext tag unknown1", eof(4, 2))
        );
        assert_eq!(
            tag_err(&bytes[..14]),
            (AT + 12, "pdb ext tag category", eof(4, 2))
        );
        assert_eq!(
            tag_err(&bytes[..26]),
            (AT + 24, "pdb ext tag flags", eof(4, 2))
        );
        assert_eq!(
            tag_err(&bytes[..28]),
            (AT + 28, "pdb ext tag unknown3", eof(1, 0))
        );
        assert_eq!(tag_err(&bytes[..30]), (AT + 30, CTX_TAG_OFFSET, eof(1, 0)));
        assert_eq!(tag_err(&bytes[..36]).0, AT + 36);
    }

    #[test]
    fn built_rows_are_rekordboxs() {
        let row = TagRow::new_category(TagId::new(2).unwrap(), "Vibe", 1).with_index_shift(0x20);
        let bytes = vibe();
        assert_eq!(row.encode().unwrap(), bytes[..bytes.len() - 1]);
        let row = TagRow::new_tag(
            TagId::new(0x8bad_f00d).unwrap(),
            TagId::new(2).unwrap(),
            "Dreamy",
            5,
        )
        .with_index_shift(0x20);
        let bytes = tag_bytes(2, 5, 0x8bad_f00d, 0, b"\x0fDreamy");
        assert_eq!(row.encode().unwrap(), bytes[..bytes.len() - 1]);
        let link = TrackTagRow::new(TrackId::new(6).unwrap(), TagId::new(0x8bad_f00d).unwrap());
        assert_eq!(link.encode().unwrap(), LINK[..16]);
    }

    #[test]
    fn a_tag_row_takes_its_rounded_up_length_and_8_bytes() {
        // As between the rows of a fresh export's table 3 page: 36 bytes take 44, 37 and
        // 40 take 48, 43 take 52.
        let id = TagId::new(9).unwrap();
        for (name, len, footprint) in [
            ("Goa", 36, 44),
            ("Dark", 37, 48),
            ("Palette", 40, 48),
            ("Build down", 43, 52),
        ] {
            let row = TagRow::new_tag(id, id, name, 0);
            assert_eq!(row.encode().unwrap().len(), len, "{name}");
            assert_eq!(row.heap_footprint(), Ok(footprint), "{name}");
        }
    }

    #[test]
    fn a_name_too_long_for_the_offset_bytes_fails_to_encode() {
        let mut row = decode_tag(&vibe());
        row.name = DeviceSqlString::new(&"x".repeat(250));
        assert_eq!(
            row.encode(),
            Err(EncodeError::LengthOverflow {
                context: CTX_TAG_OFFSET
            })
        );
    }

    #[test]
    fn link_row_errors_are_at_the_field() {
        let mut bytes = LINK;
        bytes[4] = 0;
        assert_eq!(
            located(TrackTagRow::decode(&raw(&bytes)).unwrap_err()),
            (AT + 4, "pdb ext link track", DecodeErrorKind::InvalidValue)
        );
        let mut bytes = LINK;
        bytes[8..12].fill(0);
        assert_eq!(
            located(TrackTagRow::decode(&raw(&bytes)).unwrap_err()),
            (AT + 8, "pdb ext link tag", DecodeErrorKind::InvalidValue)
        );
        let eof = |needed, available| DecodeErrorKind::UnexpectedEof { needed, available };
        let cut = |len: usize| located(TrackTagRow::decode(&raw(&LINK[..len])).unwrap_err());
        assert_eq!(cut(2), (AT, "pdb ext link unknown1", eof(4, 2)));
        assert_eq!(cut(14), (AT + 12, "pdb ext link unknown2", eof(4, 2)));
    }

    mod properties {
        use proptest::collection::vec;
        use proptest::prelude::*;

        use super::*;

        /// Strings short enough for the offset bytes.
        fn text() -> impl Strategy<Value = String> {
            prop_oneof!["[ -~]{0,100}", "\\PC{0,40}"]
        }

        fn tag_row() -> impl Strategy<Value = TagRow> {
            (
                any::<(u16, u16, u32, u32)>(),
                (
                    any::<u32>(),
                    any::<u32>(),
                    1u32..,
                    any::<u32>(),
                    any::<u8>(),
                ),
                (text(), text()),
            )
                .prop_map(
                    |(
                        (subtype, index_shift, unknown1, unknown2),
                        (category, position, id, flags, unknown3),
                        (name, unknown4),
                    )| TagRow {
                        subtype,
                        index_shift,
                        unknown1,
                        unknown2,
                        category: TagId::new(category),
                        position,
                        id: TagId::new(id).unwrap(),
                        flags,
                        unknown3,
                        name: DeviceSqlString::new(&name),
                        unknown4: DeviceSqlString::new(&unknown4),
                    },
                )
        }

        fn link_row() -> impl Strategy<Value = TrackTagRow> {
            (any::<u32>(), 1u32.., 1u32.., any::<u32>()).prop_map(
                |(unknown1, track, tag, unknown2)| TrackTagRow {
                    unknown1,
                    track: TrackId::new(track).unwrap(),
                    tag: TagId::new(tag).unwrap(),
                    unknown2,
                },
            )
        }

        /// Whatever decodes from `bytes` re-encodes to a prefix of them.
        fn check_any_bytes(bytes: &[u8]) -> Result<(), TestCaseError> {
            if let Ok(row) = TagRow::decode(&raw(bytes)) {
                let encoded = row.encode().unwrap();
                prop_assert_eq!(&bytes[..encoded.len()], &encoded[..]);
            }
            if let Ok(row) = TrackTagRow::decode(&raw(bytes)) {
                let encoded = row.encode().unwrap();
                prop_assert_eq!(&bytes[..encoded.len()], &encoded[..]);
            }
            Ok(())
        }

        proptest! {
            #[test]
            fn built_tag_rows_encode_and_decode_to_themselves(row in tag_row()) {
                let bytes = row.encode().unwrap();
                prop_assert_eq!(TagRow::decode(&raw(&bytes)).unwrap(), row);
            }

            #[test]
            fn built_link_rows_encode_and_decode_to_themselves(row in link_row()) {
                let bytes = row.encode().unwrap();
                prop_assert_eq!(bytes.len(), 16);
                prop_assert_eq!(TrackTagRow::decode(&raw(&bytes)).unwrap(), row);
            }

            #[test]
            fn decoding_arbitrary_bytes_never_panics(bytes in vec(any::<u8>(), 0..64)) {
                check_any_bytes(&bytes)?;
            }

            #[test]
            fn decoding_plausible_tag_rows_never_panics(
                fields in vec(any::<u8>(), 28),
                offsets in (25u8..40, 25u8..60),
                flag in prop_oneof![Just(0x03u8), Just(0x09), Just(0x40), Just(0x90)],
                rest in vec(any::<u8>(), 0..48),
            ) {
                // A fixed part, offsets near where the strings lie, and arbitrary bytes
                // with a string flag where the name may start.
                let mut bytes = fields;
                bytes.extend_from_slice(&[3, offsets.0, offsets.1]);
                bytes.extend(rest);
                if let Some(slot) = bytes.get_mut(usize::from(offsets.0)) {
                    *slot = flag;
                }
                check_any_bytes(&bytes)?;
            }
        }
    }
}
