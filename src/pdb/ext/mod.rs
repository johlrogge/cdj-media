//! `exportExt.pdb`: rekordbox's My Tags (ADR-023).
//!
//! The file has `export.pdb`'s page format, read with [`Pdb::from_bytes`](super::Pdb), but
//! its own table types ([`ExtTable`]). Only tables 3 (tags and categories), 4 (the links
//! between tags and tracks) and 7 (not understood) have rows in rekordbox's exports.

mod database;
mod rows;

pub use super::TagId;
pub use database::{ExtDangling, ExtDatabase, MyTag, MyTagCategory};
pub use rows::{TagKind, TagRow, TrackTagRow};

/// The tables of `exportExt.pdb`, by the `type` of their table pointer and pages.
///
/// Only for `exportExt.pdb`: `export.pdb`'s [`ExportTable`](super::ExportTable) gives the
/// same numbers other meanings (ADR-006).
///
/// ```compile_fail
/// // `Unknown` cannot be built by hand, so it can never alias a named table.
/// use cdj_media::pdb::ext::{ExtTable, UnknownExtTable};
/// let _ = ExtTable::Unknown(UnknownExtTable(3));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ExtTable {
    /// My Tags and their categories: type 3.
    Tags,
    /// The links between tags and tracks: type 4.
    TrackTags,
    /// Any other type, including 7, which holds one row that is not understood. Only
    /// [`ExtTable::from_u32`] makes one, so it never holds a named type.
    Unknown(UnknownExtTable),
}

/// The `type` value of an [`ExtTable::Unknown`]; never that of a named table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UnknownExtTable(u32);

impl UnknownExtTable {
    /// The `type` value.
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl ExtTable {
    /// The table for a `type` value.
    pub const fn from_u32(value: u32) -> Self {
        match value {
            3 => Self::Tags,
            4 => Self::TrackTags,
            other => Self::Unknown(UnknownExtTable(other)),
        }
    }

    /// The `type` value.
    pub const fn to_u32(self) -> u32 {
        match self {
            Self::Tags => 3,
            Self::TrackTags => 4,
            Self::Unknown(other) => other.get(),
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn named_types_have_their_numbers() {
        for (value, table) in [(3, ExtTable::Tags), (4, ExtTable::TrackTags)] {
            assert_eq!(ExtTable::from_u32(value), table, "{value}");
            assert_eq!(table.to_u32(), value, "{table:?}");
        }
    }

    #[test]
    fn other_types_are_unknown() {
        for value in [0, 1, 2, 5, 6, 7, 8, u32::MAX] {
            assert!(
                matches!(ExtTable::from_u32(value), ExtTable::Unknown(u) if u.get() == value),
                "{value}"
            );
        }
    }

    proptest! {
        #[test]
        fn to_u32_inverts_from_u32(value in any::<u32>()) {
            prop_assert_eq!(ExtTable::from_u32(value).to_u32(), value);
        }
    }
}
