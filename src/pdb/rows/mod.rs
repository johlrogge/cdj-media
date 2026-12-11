//! Typed rows of the `export.pdb` track table, the small tables, the playlist tables and
//! table 19's database info (ADR-005, ADR-006, ADR-007, ADR-022).

mod album;
mod artist;
mod info;
mod inline;
mod playlist;
mod tail;
mod track;

pub use album::Album;
pub use artist::Artist;
pub use info::DatabaseInfo;
pub use inline::{Artwork, Color, Genre, Key, Label};
pub use playlist::{PlaylistEntry, PlaylistNode};
pub use track::{FileType, OtherFileType, Track, TrackFields, TrackString};

use super::{ExportTable, RawRow};
use crate::error::{DecodeError, EncodeError};
pub(super) use tail::read_id;
use tail::{Layout, NameTail, TailContexts};

/// The heap bytes of a database info row: rekordbox's rows lie 40 bytes apart (ADR-022).
const DATABASE_INFO_LEN: usize = 40;

/// A typed row of the track table, one of the small `export.pdb` tables or a playlist
/// table.
///
/// Each variant's row ends after its last string; what follows it in the heap (zero
/// padding in rekordbox's files) belongs to the page, not to the row.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExportRow {
    /// A row of [`ExportTable::Tracks`].
    Track(Track),
    /// A row of [`ExportTable::Genres`].
    Genre(Genre),
    /// A row of [`ExportTable::Artists`].
    Artist(Artist),
    /// A row of [`ExportTable::Albums`].
    Album(Album),
    /// A row of [`ExportTable::Labels`].
    Label(Label),
    /// A row of [`ExportTable::Keys`].
    Key(Key),
    /// A row of [`ExportTable::Colors`].
    Color(Color),
    /// A row of [`ExportTable::Artwork`].
    Artwork(Artwork),
    /// A row of [`ExportTable::PlaylistTree`].
    PlaylistNode(PlaylistNode),
    /// A row of [`ExportTable::PlaylistEntries`].
    PlaylistEntry(PlaylistEntry),
    /// A row of [`ExportTable::History`] (table 19), the database info (ADR-022).
    DatabaseInfo(DatabaseInfo),
}

impl ExportRow {
    /// Decodes `row` as a row of `table`; `None` for tables whose rows are not typed yet
    /// (history playlists and entries, columns and the unnamed tables).
    ///
    /// # Errors
    ///
    /// The errors of the table's row type, at absolute offsets.
    pub fn decode(table: ExportTable, row: &RawRow<'_>) -> Result<Option<Self>, DecodeError> {
        Ok(Some(match table {
            ExportTable::Tracks => Self::Track(Track::decode(row)?),
            ExportTable::Genres => Self::Genre(Genre::decode(row)?),
            ExportTable::Artists => Self::Artist(Artist::decode(row)?),
            ExportTable::Albums => Self::Album(Album::decode(row)?),
            ExportTable::Labels => Self::Label(Label::decode(row)?),
            ExportTable::Keys => Self::Key(Key::decode(row)?),
            ExportTable::Colors => Self::Color(Color::decode(row)?),
            ExportTable::Artwork => Self::Artwork(Artwork::decode(row)?),
            ExportTable::PlaylistTree => Self::PlaylistNode(PlaylistNode::decode(row)?),
            ExportTable::PlaylistEntries => Self::PlaylistEntry(PlaylistEntry::decode(row)?),
            ExportTable::History => Self::DatabaseInfo(DatabaseInfo::decode(row)?),
            ExportTable::HistoryPlaylists
            | ExportTable::HistoryEntries
            | ExportTable::Columns
            | ExportTable::Unknown(_) => return Ok(None),
        }))
    }

    /// Encodes the row: the row's bytes.
    ///
    /// # Errors
    ///
    /// The errors of the row type's `encode`.
    pub fn encode(&self) -> Result<Vec<u8>, EncodeError> {
        match self {
            Self::Track(row) => row.encode(),
            Self::Genre(row) => row.encode(),
            Self::Artist(row) => row.encode(),
            Self::Album(row) => row.encode(),
            Self::Label(row) => row.encode(),
            Self::Key(row) => row.encode(),
            Self::Color(row) => row.encode(),
            Self::Artwork(row) => row.encode(),
            Self::PlaylistNode(row) => row.encode(),
            Self::PlaylistEntry(row) => row.encode(),
            Self::DatabaseInfo(row) => row.encode(),
        }
    }

    /// The table the row belongs to.
    pub(crate) fn table(&self) -> ExportTable {
        match self {
            Self::Track(_) => ExportTable::Tracks,
            Self::Genre(_) => ExportTable::Genres,
            Self::Artist(_) => ExportTable::Artists,
            Self::Album(_) => ExportTable::Albums,
            Self::Label(_) => ExportTable::Labels,
            Self::Key(_) => ExportTable::Keys,
            Self::Color(_) => ExportTable::Colors,
            Self::Artwork(_) => ExportTable::Artwork,
            Self::PlaylistNode(_) => ExportTable::PlaylistTree,
            Self::PlaylistEntry(_) => ExportTable::PlaylistEntries,
            Self::DatabaseInfo(_) => ExportTable::History,
        }
    }

    /// The row's `index_shift`, for the rows that have one: tracks, artists, albums and the
    /// database info.
    pub(crate) fn index_shift(&self) -> Option<u16> {
        match self {
            Self::Track(row) => Some(row.index_shift()),
            Self::Artist(row) => Some(row.index_shift()),
            Self::Album(row) => Some(row.index_shift()),
            Self::DatabaseInfo(row) => Some(row.index_shift()),
            Self::Genre(_)
            | Self::Label(_)
            | Self::Key(_)
            | Self::Color(_)
            | Self::Artwork(_)
            | Self::PlaylistNode(_)
            | Self::PlaylistEntry(_) => None,
        }
    }

    /// The row with `index_shift` replaced; rows without one are returned unchanged.
    #[must_use]
    pub(crate) fn with_index_shift(self, index_shift: u16) -> Self {
        match self {
            Self::Track(row) => Self::Track(row.with_index_shift(index_shift)),
            Self::Artist(row) => Self::Artist(row.with_index_shift(index_shift)),
            Self::Album(row) => Self::Album(row.with_index_shift(index_shift)),
            Self::DatabaseInfo(row) => Self::DatabaseInfo(row.with_index_shift(index_shift)),
            Self::Genre(_)
            | Self::Label(_)
            | Self::Key(_)
            | Self::Color(_)
            | Self::Artwork(_)
            | Self::PlaylistNode(_)
            | Self::PlaylistEntry(_) => self,
        }
    }

    /// How many heap bytes the row takes in a page laid out as rekordbox does: the row and
    /// the zero padding before the next row, which starts at a multiple of 4.
    ///
    /// - Genre, label, key, colour, artwork, playlist tree and playlist entry rows: the row's
    ///   length rounded up to a multiple of 4.
    /// - Artist and album rows: the length the row would have in the far layout, rounded up
    ///   to a multiple of 4, plus 4.
    /// - Track rows: the length the row would have if every string started at a multiple of
    ///   4, rounded up to a multiple of 4, plus 4.
    /// - Database info rows: 40 bytes, as rekordbox's 7 row versions lie in the fresh
    ///   export's table 19 page (ADR-022). All of them hold a 10-character date; a longer
    ///   row takes its length rounded up to a multiple of 4.
    ///
    /// A row whose gap bytes make it longer than that (rekordbox never writes one) is sized
    /// by its own length instead, so it never overlaps the next row. The rules hold between
    /// every pair of real rows with zero bytes between them, and for the last row of each
    /// page up to `used_size` (`writer::local::real_heap_footprints_match_the_gaps`).
    ///
    /// # Errors
    ///
    /// The errors of [`encode`](Self::encode).
    pub(crate) fn heap_footprint(&self) -> Result<usize, EncodeError> {
        /// What artist, album and track rows take after their rounded-up length.
        const TRAILER: usize = 4;
        let len = self.encode()?.len();
        let (sized, trailer) = match self {
            Self::Track(row) => (row.aligned_len(), TRAILER),
            Self::Artist(row) => (row.far_len(), TRAILER),
            Self::Album(row) => (row.far_len(), TRAILER),
            Self::Genre(_)
            | Self::Label(_)
            | Self::Key(_)
            | Self::Color(_)
            | Self::Artwork(_)
            | Self::PlaylistNode(_)
            | Self::PlaylistEntry(_) => (len, 0),
            Self::DatabaseInfo(_) => (DATABASE_INFO_LEN, 0),
        };
        sized
            .max(len)
            .checked_next_multiple_of(4)
            .and_then(|sized| sized.checked_add(trailer))
            .ok_or(EncodeError::LengthOverflow {
                context: "pdb row heap footprint",
            })
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    use super::super::RawRow;

    /// Absolute file offset of every test row.
    pub(crate) const AT: u64 = 0x1234;

    /// A row over `bytes` at [`AT`].
    pub(crate) fn raw(bytes: &[u8]) -> RawRow<'_> {
        RawRow::new(0x10, bytes, AT)
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::{AT, raw};
    use super::*;
    use crate::pdb::{
        AlbumId, ArtistId, ArtworkId, ColorId, GenreId, KeyId, LabelId, PlaylistId, TrackId,
    };

    /// One built row of every typed table.
    fn built_rows() -> Vec<(ExportTable, ExportRow)> {
        let track = TrackFields {
            title: "Jóga".into(),
            isrc: "GBAYE9700001".into(),
            artist_id: ArtistId::new(2),
            album_id: AlbumId::new(3),
            ..TrackFields::default()
        };
        vec![
            (
                ExportTable::Tracks,
                ExportRow::Track(Track::new(TrackId::new(8).unwrap(), track).unwrap()),
            ),
            (
                ExportTable::Genres,
                ExportRow::Genre(Genre::new(GenreId::new(1).unwrap(), "House")),
            ),
            (
                ExportTable::Artists,
                ExportRow::Artist(Artist::new(ArtistId::new(2).unwrap(), "Björk")),
            ),
            (
                ExportTable::Albums,
                ExportRow::Album(Album::new(
                    AlbumId::new(3).unwrap(),
                    "Debut",
                    ArtistId::new(2),
                )),
            ),
            (
                ExportTable::Labels,
                ExportRow::Label(Label::new(LabelId::new(4).unwrap(), "One Little")),
            ),
            (
                ExportTable::Keys,
                ExportRow::Key(Key::new(KeyId::new(5).unwrap(), "8A")),
            ),
            (
                ExportTable::Colors,
                ExportRow::Color(Color::new(ColorId::new(6).unwrap(), "Aqua")),
            ),
            (
                ExportTable::Artwork,
                ExportRow::Artwork(Artwork::new(ArtworkId::new(7).unwrap(), "/a.jpg")),
            ),
            (
                ExportTable::PlaylistTree,
                ExportRow::PlaylistNode(PlaylistNode::new(
                    PlaylistId::new(9).unwrap(),
                    None,
                    0,
                    false,
                    "Warmup",
                )),
            ),
            (
                ExportTable::PlaylistEntries,
                ExportRow::PlaylistEntry(PlaylistEntry::new(
                    1,
                    TrackId::new(8).unwrap(),
                    PlaylistId::new(9).unwrap(),
                )),
            ),
            (
                ExportTable::History,
                ExportRow::DatabaseInfo(DatabaseInfo::new(6, "2026-11-19")),
            ),
        ]
    }

    #[test]
    fn a_database_info_row_takes_40_bytes() {
        // rekordbox's rows lie 40 bytes apart: 31 bytes of row and 9 of padding.
        let row = ExportRow::DatabaseInfo(DatabaseInfo::new(6, "2026-11-19"));
        assert_eq!(footprint(row), (31, 40));
        let row = ExportRow::DatabaseInfo(DatabaseInfo::new(6, &"x".repeat(20)));
        assert_eq!(footprint(row), (41, 44));
    }

    #[test]
    fn a_database_info_row_has_an_index_shift() {
        let row = ExportRow::DatabaseInfo(DatabaseInfo::new(6, "2026-11-19"));
        assert_eq!(row.index_shift(), Some(0));
        assert_eq!(row.with_index_shift(0xc0).index_shift(), Some(0xc0));
    }

    #[test]
    fn playlist_rows_take_their_length_rounded_up_to_4() {
        let node = |name: &str| {
            let id = PlaylistId::new(1).unwrap();
            ExportRow::PlaylistNode(PlaylistNode::new(id, None, 0, false, name))
        };
        // The fresh export's row: 0x14 + 1 + 13 = 34 bytes, padded to 36.
        assert_eq!(footprint(node("x".repeat(13).as_str())), (34, 36));
        assert_eq!(footprint(node("abc")), (24, 24));
        let entry = PlaylistEntry::new(1, TrackId::new(2).unwrap(), PlaylistId::new(3).unwrap());
        assert_eq!(footprint(ExportRow::PlaylistEntry(entry)), (12, 12));
    }

    #[test]
    fn a_row_knows_its_table() {
        for (table, row) in built_rows() {
            assert_eq!(row.table(), table);
        }
    }

    #[test]
    fn decode_picks_the_row_type_of_the_table() {
        for (table, row) in built_rows() {
            let bytes = row.encode().unwrap();
            assert!(!bytes.is_empty(), "{table:?}");
            let decoded = ExportRow::decode(table, &raw(&bytes)).unwrap();
            assert_eq!(decoded, Some(row), "{table:?}");
        }
    }

    fn footprint(row: ExportRow) -> (usize, usize) {
        (row.encode().unwrap().len(), row.heap_footprint().unwrap())
    }

    #[test]
    fn rows_with_one_inline_string_take_their_length_rounded_up_to_4() {
        let genre = |name| ExportRow::Genre(Genre::new(GenreId::new(1).unwrap(), name));
        assert_eq!(footprint(genre("House")), (10, 12));
        assert_eq!(footprint(genre("Pop")), (8, 8));
        let key = ExportRow::Key(Key::new(KeyId::new(5).unwrap(), "8A"));
        assert_eq!(footprint(key), (11, 12));
        let color = ExportRow::Color(Color::new(ColorId::new(1).unwrap(), "Pink"));
        assert_eq!(footprint(color), (13, 16));
        let label = ExportRow::Label(Label::new(LabelId::new(4).unwrap(), "Ö"));
        assert_eq!(footprint(label), (10, 12));
        let artwork = ExportRow::Artwork(Artwork::new(ArtworkId::new(7).unwrap(), "/a.jpg"));
        assert_eq!(footprint(artwork), (11, 12));
    }

    #[test]
    fn artists_and_albums_take_their_far_length_rounded_up_to_4_plus_4() {
        let artist = |name| ExportRow::Artist(Artist::new(ArtistId::new(2).unwrap(), name));
        // Near 10 + 5; far 12 + 5 = 17, rounded up to 20, plus 4.
        assert_eq!(footprint(artist("Abba")), (15, 24));
        // 12 + 4 = 16 either way (near with a 2-byte gap), plus 4.
        assert_eq!(footprint(artist("Ab")), (13, 20));
        assert_eq!(footprint(artist("Ö")), (18, 24));
        let (album_id, artist_id) = (AlbumId::new(3).unwrap(), ArtistId::new(2));
        let album = |name| ExportRow::Album(Album::new(album_id, name, artist_id));
        // Near 0x16 + 6; far 0x18 + 6 = 30, rounded up to 32, plus 4.
        assert_eq!(footprint(album("Debut")), (28, 36));
        assert_eq!(footprint(album("Ö")), (30, 36));
    }

    #[test]
    fn a_gap_longer_than_rekordbox_writes_never_overlaps_the_next_row() {
        let artist = Artist::new(ArtistId::new(2).unwrap(), "Abba");
        let artist = artist.with_name_gap(vec![0; 20]);
        assert_eq!(footprint(ExportRow::Artist(artist)), (35, 40));
    }

    #[test]
    fn tracks_take_every_string_rounded_up_to_4_plus_4() {
        let fields = TrackFields {
            title: "Jóga".into(),
            isrc: "GBAYE9700001".into(),
            date_added: "2024-01-02".into(),
            ..TrackFields::default()
        };
        let track = Track::new(TrackId::new(8).unwrap(), fields).unwrap();
        let strings: Vec<usize> = TrackString::ALL
            .iter()
            .map(|&s| track.string(s).encoded_len())
            .collect();
        // ISRC 4 + 1 + 12 + 1; "2", "1", "ON", "ON", the date and the UTF-16 title; the
        // other 14 slots are empty short strings.
        assert_eq!(
            strings,
            [
                18, 1, 2, 2, 1, 1, 3, 3, 1, 1, 11, 1, 1, 1, 1, 1, 1, 12, 1, 1, 1
            ]
        );
        // The fixed part (0x88), then 20 + 9 × 4 + 12 + 6 × 4 + 12 + 3 × 4, then 4.
        let row = ExportRow::Track(track);
        assert_eq!(row.heap_footprint().unwrap(), 0x88 + 116 + 4);
        assert_eq!(
            row.encode().unwrap().len(),
            // The title is aligned after 2 gap bytes.
            0x88 + strings.iter().sum::<usize>() + 2
        );
    }

    #[test]
    fn untyped_tables_decode_to_none() {
        for table in [
            ExportTable::HistoryPlaylists,
            ExportTable::HistoryEntries,
            ExportTable::Columns,
            ExportTable::from_u32(9),
            ExportTable::from_u32(17),
        ] {
            assert_eq!(ExportRow::decode(table, &raw(&[0; 64])), Ok(None));
        }
    }

    #[test]
    fn decode_errors_come_from_the_row_type() {
        let e = ExportRow::decode(ExportTable::Labels, &raw(&[0, 0, 0, 0, 3])).unwrap_err();
        assert_eq!((e.offset, e.context), (AT, "pdb label id"));
        let e = ExportRow::decode(ExportTable::Tracks, &raw(&[0; 0x42])).unwrap_err();
        assert_eq!((e.offset, e.context), (AT + 0x40, "pdb track album_id"));
    }

    mod properties {
        use proptest::collection::vec;
        use proptest::prelude::*;

        use super::*;

        const TABLES: [ExportTable; 11] = [
            ExportTable::History,
            ExportTable::Tracks,
            ExportTable::Genres,
            ExportTable::Artists,
            ExportTable::Albums,
            ExportTable::Labels,
            ExportTable::Keys,
            ExportTable::Colors,
            ExportTable::Artwork,
            ExportTable::PlaylistTree,
            ExportTable::PlaylistEntries,
        ];

        fn name() -> impl Strategy<Value = String> {
            prop_oneof![any::<String>(), "[ -~]{120,130}"]
        }

        fn id() -> impl Strategy<Value = u32> {
            1u32..
        }

        /// A subtype: near, far, or anything else.
        fn subtype(near: u16, far: u16) -> impl Strategy<Value = u16> {
            prop_oneof![Just(near), Just(far), any::<u16>()]
        }

        /// Any row a builder and the crate-private setters can make, with its table.
        fn row() -> impl Strategy<Value = (ExportTable, ExportRow)> {
            prop_oneof![
                (id(), name()).prop_map(|(id, name)| (
                    ExportTable::Genres,
                    ExportRow::Genre(Genre::new(GenreId::new(id).unwrap(), &name))
                )),
                (id(), name()).prop_map(|(id, name)| (
                    ExportTable::Labels,
                    ExportRow::Label(Label::new(LabelId::new(id).unwrap(), &name))
                )),
                (id(), name()).prop_map(|(id, name)| (
                    ExportTable::Artwork,
                    ExportRow::Artwork(Artwork::new(ArtworkId::new(id).unwrap(), &name))
                )),
                (id(), any::<u32>(), name()).prop_map(|(id, id2, name)| (
                    ExportTable::Keys,
                    ExportRow::Key(Key::new(KeyId::new(id).unwrap(), &name).with_id2(id2))
                )),
                (1u16.., any::<(u32, u8, u8)>(), name()).prop_map(|(id, unknowns, name)| (
                    ExportTable::Colors,
                    ExportRow::Color(
                        Color::new(ColorId::new(id).unwrap(), &name)
                            .with_unknown1(unknowns.0)
                            .with_unknown2(unknowns.1)
                            .with_unknown3(unknowns.2)
                    )
                )),
                (
                    id(),
                    name(),
                    subtype(0x60, 0x64),
                    any::<(u16, u8)>(),
                    vec(any::<u8>(), 0..8)
                )
                    .prop_map(|(id, name, subtype, (shift, marker), gap)| (
                        ExportTable::Artists,
                        ExportRow::Artist(
                            Artist::new(ArtistId::new(id).unwrap(), &name)
                                .with_subtype(subtype)
                                .with_index_shift(shift)
                                .with_unknown1(u16::from(marker))
                                .with_name_gap(gap)
                        )
                    )),
                (
                    (id(), any::<u32>(), name()),
                    subtype(0x80, 0x84),
                    any::<(u16, u32, u32, u8)>(),
                    vec(any::<u8>(), 0..8)
                )
                    .prop_map(|((id, artist, name), subtype, unknowns, gap)| (
                        ExportTable::Albums,
                        ExportRow::Album(
                            Album::new(AlbumId::new(id).unwrap(), &name, ArtistId::new(artist))
                                .with_subtype(subtype)
                                .with_index_shift(unknowns.0)
                                .with_unknown1(unknowns.1)
                                .with_unknown2(unknowns.2)
                                .with_unknown3(u16::from(unknowns.3))
                                .with_name_gap(gap)
                        )
                    )),
                (
                    (id(), any::<u32>(), any::<u32>(), name()),
                    any::<(bool, u32, u32)>()
                )
                    .prop_map(
                        |((id, parent, sort_order, name), (folder, unknown, raw))| (
                            ExportTable::PlaylistTree,
                            ExportRow::PlaylistNode(
                                PlaylistNode::new(
                                    PlaylistId::new(id).unwrap(),
                                    PlaylistId::new(parent),
                                    sort_order,
                                    folder,
                                    &name
                                )
                                .with_unknown(unknown)
                                .with_raw_is_folder(raw)
                            )
                        )
                    ),
                (any::<u32>(), id(), id()).prop_map(|(index, track, playlist)| (
                    ExportTable::PlaylistEntries,
                    ExportRow::PlaylistEntry(PlaylistEntry::new(
                        index,
                        TrackId::new(track).unwrap(),
                        PlaylistId::new(playlist).unwrap()
                    ))
                )),
                // Dates short enough for the offset bytes.
                (
                    any::<(u32, u16)>(),
                    prop_oneof!["[ -~]{0,120}", "\\PC{0,40}"]
                )
                    .prop_map(|((count, shift), date)| (
                        ExportTable::History,
                        ExportRow::DatabaseInfo(
                            DatabaseInfo::new(count, &date).with_index_shift(shift)
                        )
                    )),
            ]
        }

        /// Decodes `bytes` as a row of every typed table; whatever decodes must re-encode to
        /// a prefix of `bytes`.
        fn check_any_bytes(bytes: &[u8]) -> Result<(), TestCaseError> {
            for table in TABLES {
                if let Ok(Some(row)) = ExportRow::decode(table, &raw(bytes)) {
                    let encoded = row.encode().unwrap();
                    prop_assert_eq!(&bytes[..encoded.len()], &encoded[..], "{:?}", table);
                }
            }
            Ok(())
        }

        proptest! {
            #[test]
            fn built_rows_encode_and_decode_to_themselves((table, row) in row()) {
                let bytes = row.encode().unwrap();
                let decoded = ExportRow::decode(table, &raw(&bytes)).unwrap();
                prop_assert_eq!(decoded, Some(row));
            }

            #[test]
            fn a_row_fits_its_footprint_which_keeps_rows_aligned((_, row) in row()) {
                let footprint = row.heap_footprint().unwrap();
                prop_assert!(footprint >= row.encode().unwrap().len());
                prop_assert_eq!(footprint % 4, 0);
            }

            #[test]
            fn decoding_arbitrary_bytes_never_panics(bytes in vec(any::<u8>(), 0..64)) {
                check_any_bytes(&bytes)?;
            }

            #[test]
            fn decoding_plausible_rows_never_panics(
                subtype in prop_oneof![
                    Just(0x60u16), Just(0x64), Just(0x80), Just(0x84), any::<u16>()
                ],
                id in 0u32..4,
                offset in 0u8..0x30,
                flag in prop_oneof![Just(0x03u8), Just(0x09), Just(0x40), Just(0x90)],
                rest in vec(any::<u8>(), 0..48),
            ) {
                // Near and far artist and album fixed parts with small values, then
                // arbitrary bytes with a string flag where the name may start.
                let mut bytes = subtype.to_le_bytes().to_vec();
                bytes.extend_from_slice(&[0, 0]);
                for value in [id, id, id, 0] {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                bytes[8] = 3;
                bytes[9] = offset;
                bytes[0x0a] = offset;
                bytes.extend_from_slice(&[3, offset, offset, 0]);
                bytes.extend(rest);
                if let Some(slot) = bytes.get_mut(usize::from(offset)) {
                    *slot = flag;
                }
                check_any_bytes(&bytes)?;
            }
        }
    }
}
