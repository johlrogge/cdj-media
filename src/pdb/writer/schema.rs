//! What the file writer (`file::write_file`) needs to know of a database: its row type, its
//! number of tables and the rows some tables always hold (ADR-023). `export.pdb` is
//! [`ExportSchema`]; `exportExt.pdb` has its own schema in `pdb::ext`.

use super::super::ext::{ExtTable, TagRow, TrackTagRow};
use super::super::{ExportRow, ExportTable};
use super::HeapRow;
use super::fixed::{column_rows, default_colors, ext_table_7_rows, table_17_rows, table_18_rows};
use crate::error::EncodeError;

/// A typed row the page writer lays out: its table, its `index_shift` if it has one, its
/// bytes and the heap bytes it takes.
pub(crate) trait PageRow: Sized {
    /// The `type` of the row's table.
    fn page_type(&self) -> u32;

    /// The row's `index_shift`, for the row types that have one.
    fn shift(&self) -> Option<u16>;

    /// The row with `index_shift` replaced; rows without one are returned unchanged.
    #[must_use]
    fn with_shift(self, shift: u16) -> Self;

    /// The row's bytes.
    ///
    /// # Errors
    ///
    /// The row type's encoding errors.
    fn bytes(&self) -> Result<Vec<u8>, EncodeError>;

    /// The heap bytes the row takes before the next row, at least its length.
    ///
    /// # Errors
    ///
    /// The row type's encoding errors.
    fn footprint(&self) -> Result<usize, EncodeError>;
}

/// A database file the writer lays out: tables of types 0 to `TABLE_COUNT − 1`.
pub(crate) trait Schema {
    /// The typed rows of the file.
    type Row: PageRow;

    /// The number of tables, each of its own type, in type order.
    const TABLE_COUNT: u32;

    /// The order in which rekordbox writes the tables with data, by type, when it is known:
    /// their data pages get `sequence`s from [`FIRST_DATA_SEQUENCE`](Self::FIRST_DATA_SEQUENCE)
    /// in this order (each table's in chain order), and their `empty_candidate`s in this
    /// order; unlisted tables follow in type order. `None` (`export.pdb`): data pages get
    /// `sequence`s in page order, and candidates go in type order.
    const WRITE_ORDER: Option<&'static [u32]> = None;

    /// `sequence` of the first data page written; the real stick's colour page has 2, the
    /// column page 3.
    const FIRST_DATA_SEQUENCE: u32 = 2;

    /// The encoded rows table `page_type` always holds, instead of any typed rows; `None`
    /// for a table of typed rows.
    ///
    /// # Errors
    ///
    /// The errors of encoding the rows.
    fn fixed_rows(page_type: u32) -> Result<Option<Vec<HeapRow>>, EncodeError>;

    /// The typed rows table `page_type` holds when it is given none.
    fn default_rows(page_type: u32) -> Vec<Self::Row>;
}

impl PageRow for ExportRow {
    fn page_type(&self) -> u32 {
        self.table().to_u32()
    }

    fn shift(&self) -> Option<u16> {
        self.index_shift()
    }

    fn with_shift(self, shift: u16) -> Self {
        self.with_index_shift(shift)
    }

    fn bytes(&self) -> Result<Vec<u8>, EncodeError> {
        self.encode()
    }

    fn footprint(&self) -> Result<usize, EncodeError> {
        self.heap_footprint()
    }
}

/// `export.pdb`: 20 tables; colours default to rekordbox's, and the browse columns and
/// tables 17 and 18 always hold rekordbox's rows (`fixed`).
pub(crate) struct ExportSchema;

/// The type of the unnamed table 17, which holds fixed rows ([`table_17_rows`]).
const TABLE_17: u32 = 17;
/// The type of the unnamed table 18, which holds fixed rows ([`table_18_rows`]).
const TABLE_18: u32 = 18;

impl Schema for ExportSchema {
    type Row = ExportRow;
    /// Types 0 to 19, as on the real stick.
    const TABLE_COUNT: u32 = 20;

    fn fixed_rows(page_type: u32) -> Result<Option<Vec<HeapRow>>, EncodeError> {
        Ok(match page_type {
            _ if ExportTable::from_u32(page_type) == ExportTable::Columns => Some(column_rows()?),
            TABLE_17 => Some(table_17_rows()),
            TABLE_18 => Some(table_18_rows()),
            _ => None,
        })
    }

    fn default_rows(page_type: u32) -> Vec<ExportRow> {
        if ExportTable::from_u32(page_type) == ExportTable::Colors {
            default_colors()
        } else {
            Vec::new()
        }
    }
}

/// A typed row of `exportExt.pdb` (ADR-023).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExtRow {
    /// A row of table 3: a tag or a category.
    Tag(TagRow),
    /// A row of table 4: a link between a tag and a track.
    Link(TrackTagRow),
}

impl PageRow for ExtRow {
    fn page_type(&self) -> u32 {
        match self {
            Self::Tag(_) => ExtTable::Tags.to_u32(),
            Self::Link(_) => ExtTable::TrackTags.to_u32(),
        }
    }

    fn shift(&self) -> Option<u16> {
        match self {
            Self::Tag(row) => Some(row.index_shift()),
            Self::Link(_) => None,
        }
    }

    fn with_shift(self, shift: u16) -> Self {
        match self {
            Self::Tag(row) => Self::Tag(row.with_index_shift(shift)),
            Self::Link(_) => self,
        }
    }

    fn bytes(&self) -> Result<Vec<u8>, EncodeError> {
        match self {
            Self::Tag(row) => row.encode(),
            Self::Link(row) => row.encode(),
        }
    }

    fn footprint(&self) -> Result<usize, EncodeError> {
        match self {
            Self::Tag(row) => row.heap_footprint(),
            // 16 bytes, a multiple of 4: rows lie 16 bytes apart.
            Self::Link(row) => Ok(row.encode()?.len()),
        }
    }
}

/// `exportExt.pdb`: 9 tables; table 7 always holds rekordbox's one row
/// ([`ext_table_7_rows`]).
pub(crate) struct ExtSchema;

/// The type of `exportExt.pdb`'s table 7, which holds a fixed row.
const EXT_TABLE_7: u32 = 7;

impl Schema for ExtSchema {
    type Row = ExtRow;
    /// Types 0 to 8, as in every fixture.
    const TABLE_COUNT: u32 = 9;
    /// In a fresh export (`rekordbox-hw1`), table 7's page has `sequence` 1, like the index
    /// pages (written when the file was created), then tags 2 and links 3; the empty
    /// candidates go to 7, 3 and 4 in that order (19, 20, 21).
    const WRITE_ORDER: Option<&'static [u32]> = Some(&[
        EXT_TABLE_7,
        ExtTable::Tags.to_u32(),
        ExtTable::TrackTags.to_u32(),
    ]);
    const FIRST_DATA_SEQUENCE: u32 = 1;

    fn fixed_rows(page_type: u32) -> Result<Option<Vec<HeapRow>>, EncodeError> {
        Ok((page_type == EXT_TABLE_7).then(ext_table_7_rows))
    }

    fn default_rows(_: u32) -> Vec<ExtRow> {
        Vec::new()
    }
}
