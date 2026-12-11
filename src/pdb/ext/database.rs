//! The domain model of an `exportExt.pdb`: My Tag categories, tags, and the tags of each
//! track (ADR-023).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use super::super::{Page, Pdb, RawRow, TagId, TrackId};
use super::{ExtTable, TagKind, TagRow, TrackTagRow};
use crate::error::{DecodeError, DecodeErrorKind};

/// Row offset of a tag row's `category`.
const CATEGORY_AT: u64 = 12;
/// Row offset of a tag row's `id`.
const ID_AT: u64 = 20;

/// A My Tag category, such as rekordbox's "Genre" or "Components".
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MyTagCategory {
    id: TagId,
    name: String,
    position: u32,
}

impl MyTagCategory {
    /// The category's id.
    pub fn id(&self) -> TagId {
        self.id
    }

    /// The category's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The category's place among the categories.
    pub fn position(&self) -> u32 {
        self.position
    }
}

/// A My Tag: a name in a category, which tracks are tagged with.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MyTag {
    id: TagId,
    category: TagId,
    name: String,
    position: u32,
}

impl MyTag {
    /// The tag's id.
    pub fn id(&self) -> TagId {
        self.id
    }

    /// The id of the tag's category; see [`ExtDatabase::category_of`].
    pub fn category(&self) -> TagId {
        self.category
    }

    /// The tag's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The tag's place within its category.
    pub fn position(&self) -> u32 {
        self.position
    }
}

/// A reference of an `exportExt.pdb` that names a record the file doesn't have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ExtDangling {
    /// A tag whose category is not a category of the file.
    TagCategory {
        /// The tag.
        tag: TagId,
        /// The category it names.
        category: TagId,
    },
    /// A link of a track to a tag that is not a tag of the file.
    LinkTag {
        /// The linked track.
        track: TrackId,
        /// The tag it names.
        tag: TagId,
    },
}

/// A row of table 3 as a domain value.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Record {
    Category(MyTagCategory),
    Tag(MyTag),
}

impl Record {
    /// The row's domain value; `None` for a tag of no category, which can't be one.
    fn from_row(row: &TagRow) -> Option<Self> {
        let (id, name, position) = (row.id(), row.name().as_str().to_owned(), row.position());
        Some(match row.kind() {
            TagKind::Category => Self::Category(MyTagCategory { id, name, position }),
            TagKind::Tag => Self::Tag(MyTag {
                id,
                category: row.category()?,
                name,
                position,
            }),
        })
    }
}

/// The My Tags of an `exportExt.pdb` (ADR-023): categories, tags, and the tags of each
/// track.
///
/// Ids are opaque ([`TagId`]); records are ordered by their positions, never by id.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExtDatabase {
    /// Keyed by raw id, which only makes the order deterministic.
    categories: BTreeMap<u32, MyTagCategory>,
    /// Keyed by raw id, which only makes the order deterministic.
    tags: BTreeMap<u32, MyTag>,
    /// The raw ids of each tagged track's tags: a set, as real files repeat links.
    links: BTreeMap<TrackId, BTreeSet<u32>>,
}

impl ExtDatabase {
    /// Decodes table 3 (categories and tags) and table 4 (the links between tags and
    /// tracks) of an `exportExt.pdb`, each along its page chain. A table the file doesn't
    /// have is empty; other tables are ignored. Links are the set of distinct (track, tag)
    /// pairs: rekordbox's files repeat link rows. References are not checked; see
    /// [`dangling_references`](Self::dangling_references).
    ///
    /// # Errors
    ///
    /// A [`DecodeError`] at an absolute offset:
    /// - the typed rows' errors;
    /// - [`InvalidValue`](DecodeErrorKind::InvalidValue) at the `category` of a tag (not a
    ///   category) whose category is 0;
    /// - [`DuplicateId`](DecodeErrorKind::DuplicateId) at the id of a table 3 row whose id
    ///   an earlier row has with another kind, name, position or category. Identical
    ///   repeats load once.
    pub fn from_pdb(pdb: &Pdb) -> Result<Self, DecodeError> {
        let mut records = BTreeMap::new();
        for raw in table_rows(pdb, ExtTable::Tags) {
            let row = TagRow::decode(&raw)?;
            let at = |field: u64| raw.file_offset().saturating_add(field);
            let record = Record::from_row(&row).ok_or_else(|| {
                DecodeError::new(
                    at(CATEGORY_AT),
                    "pdb ext tag category",
                    DecodeErrorKind::InvalidValue,
                )
            })?;
            let id = row.id().get();
            match records.entry(id) {
                Entry::Vacant(slot) => {
                    slot.insert(record);
                }
                Entry::Occupied(slot) if *slot.get() == record => {}
                Entry::Occupied(_) => {
                    return Err(DecodeError::new(
                        at(ID_AT),
                        "pdb ext tag id",
                        DecodeErrorKind::DuplicateId { id },
                    ));
                }
            }
        }
        let (mut categories, mut tags) = (BTreeMap::new(), BTreeMap::new());
        for (id, record) in records {
            match record {
                Record::Category(category) => {
                    categories.insert(id, category);
                }
                Record::Tag(tag) => {
                    tags.insert(id, tag);
                }
            }
        }
        let mut links: BTreeMap<TrackId, BTreeSet<u32>> = BTreeMap::new();
        for raw in table_rows(pdb, ExtTable::TrackTags) {
            let row = TrackTagRow::decode(&raw)?;
            links
                .entry(row.track())
                .or_default()
                .insert(row.tag().get());
        }
        Ok(Self {
            categories,
            tags,
            links,
        })
    }

    /// Every category, in position order.
    pub fn categories(&self) -> impl Iterator<Item = &MyTagCategory> + '_ {
        let mut categories: Vec<&MyTagCategory> = self.categories.values().collect();
        categories.sort_by_key(|c| c.position);
        categories.into_iter()
    }

    /// The category with id `id`.
    pub fn category(&self, id: TagId) -> Option<&MyTagCategory> {
        self.categories.get(&id.get())
    }

    /// The tag with id `id`.
    pub fn tag(&self, id: TagId) -> Option<&MyTag> {
        self.tags.get(&id.get())
    }

    /// The tags of category `category`, in position order; empty for an id that is no
    /// category.
    pub fn tags_in(&self, category: TagId) -> impl Iterator<Item = &MyTag> + '_ {
        let mut tags: Vec<&MyTag> = self
            .tags
            .values()
            .filter(|t| t.category == category)
            .collect();
        tags.sort_by_key(|t| t.position);
        tags.into_iter()
    }

    /// The tags of `track`, by category position, then by position within the category; a
    /// tag whose category is missing comes last. Links to a missing tag are skipped (see
    /// [`dangling_references`](Self::dangling_references)); empty for an untagged track.
    pub fn tags_of(&self, track: TrackId) -> Vec<&MyTag> {
        let mut tags: Vec<&MyTag> = self
            .links
            .get(&track)
            .into_iter()
            .flatten()
            .filter_map(|id| self.tags.get(id))
            .collect();
        tags.sort_by_key(|t| {
            let category = self.category_of(t).map(MyTagCategory::position);
            (category.is_none(), category, t.position)
        });
        tags
    }

    /// The tag's category; `None` when it is dangling.
    pub fn category_of(&self, tag: &MyTag) -> Option<&MyTagCategory> {
        self.category(tag.category)
    }

    /// Every track with a link, in track id order.
    pub fn tagged_tracks(&self) -> impl Iterator<Item = TrackId> + '_ {
        self.links.keys().copied()
    }

    /// The references that name a record the file doesn't have, computed on demand: tags
    /// whose category is missing, then links to a missing tag (a category is no tag), by
    /// track. Links to tracks are not checked: the tracks are in `export.pdb`.
    pub fn dangling_references(&self) -> impl Iterator<Item = ExtDangling> + '_ {
        let tags = self
            .tags
            .values()
            .filter(|t| self.category_of(t).is_none())
            .map(|t| ExtDangling::TagCategory {
                tag: t.id,
                category: t.category,
            });
        let links = self.links.iter().flat_map(move |(&track, tags)| {
            tags.iter()
                .filter(|id| !self.tags.contains_key(id))
                .filter_map(move |&id| {
                    Some(ExtDangling::LinkTag {
                        track,
                        tag: TagId::new(id)?,
                    })
                })
        });
        tags.chain(links)
    }
}

/// The present rows of the first table of type `table`, along its page chain; none when
/// the file has no such table.
fn table_rows(pdb: &Pdb, table: ExtTable) -> impl Iterator<Item = RawRow<'_>> + '_ {
    pdb.tables()
        .iter()
        .find(|pointer| pointer.raw_type() == table.to_u32())
        .into_iter()
        .flat_map(|pointer| pdb.pages_of(pointer))
        .flat_map(Page::rows)
}

#[cfg(test)]
mod tests {
    use super::super::super::testutil::{LEN, data_page, file};
    use super::super::rows::testutil::{link_bytes, tag_bytes};
    use super::*;
    use crate::DecodeErrorKind;

    /// A data page of type `kind` holding `rows`, each at a multiple of 4.
    fn page(index: u32, kind: u32, next: u32, rows: &[Vec<u8>]) -> Vec<u8> {
        let mut heap = Vec::new();
        let mut offsets = Vec::new();
        for row in rows {
            offsets.push((heap.len() as u16, true));
            heap.extend_from_slice(row);
            heap.resize(heap.len().next_multiple_of(4), 0);
        }
        data_page(index, kind, next, &heap, &offsets)
    }

    /// A file of table 3 on page 1, table 4 chained over pages 2 and 3, and table 7 on
    /// page 4, whose one row is neither a tag nor a link.
    fn ext_file(tags: &[Vec<u8>], links: [&[Vec<u8>]; 2]) -> Pdb {
        let bytes = file(
            &[[3, 9, 1, 1], [4, 9, 2, 3], [7, 9, 4, 4]],
            &[
                page(1, 3, 9, tags),
                page(2, 4, 3, links[0]),
                page(3, 4, 9, links[1]),
                page(4, 7, 9, &[vec![0, 7, 0, 0, 0, 0, 0, 0]]),
            ],
        );
        Pdb::from_bytes(&bytes).unwrap()
    }

    fn tag(id: u32) -> TagId {
        TagId::new(id).unwrap()
    }

    fn track(id: u32) -> TrackId {
        TrackId::new(id).unwrap()
    }

    /// Categories "Mood" (2, at 0) and "Vibe" (1, at 1); tags "Warm" (0xa1, Vibe at 1),
    /// "Dark" (0xa2, Vibe at 0) and "Peak" (0xb1, Mood at 0). Made up, not rekordbox's.
    fn library() -> Vec<Vec<u8>> {
        vec![
            tag_bytes(0, 1, 1, 1, b"\x0bVibe"),
            tag_bytes(1, 1, 0xa1, 0, b"\x0bWarm"),
            tag_bytes(0, 0, 2, 1, b"\x0bMood"),
            tag_bytes(1, 0, 0xa2, 0, b"\x0bDark"),
            tag_bytes(2, 0, 0xb1, 0, b"\x0bPeak"),
        ]
    }

    fn ids<'a>(tags: impl IntoIterator<Item = &'a MyTag>) -> Vec<TagId> {
        tags.into_iter().map(MyTag::id).collect()
    }

    #[test]
    fn categories_and_tags_come_in_position_order() {
        let ext = ExtDatabase::from_pdb(&ext_file(&library(), [&[], &[]])).unwrap();
        let categories: Vec<(TagId, &str, u32)> = ext
            .categories()
            .map(|c| (c.id(), c.name(), c.position()))
            .collect();
        assert_eq!(categories, [(tag(2), "Mood", 0), (tag(1), "Vibe", 1)]);
        assert_eq!(ids(ext.tags_in(tag(1))), [tag(0xa2), tag(0xa1)]);
        assert_eq!(ids(ext.tags_in(tag(2))), [tag(0xb1)]);
        assert_eq!(ids(ext.tags_in(tag(0xa1))), []);
        let warm = ext.tag(tag(0xa1)).unwrap();
        assert_eq!(
            (warm.name(), warm.category(), warm.position()),
            ("Warm", tag(1), 1)
        );
        assert_eq!(ext.category_of(warm).map(MyTagCategory::name), Some("Vibe"));
        assert_eq!(ext.category(tag(2)).map(MyTagCategory::position), Some(0));
        assert!(ext.category(tag(0xa1)).is_none() && ext.tag(tag(1)).is_none());
        assert_eq!(ext.tagged_tracks().count(), 0);
        assert_eq!(ext.dangling_references().count(), 0);
    }

    #[test]
    fn links_are_a_set_and_a_tracks_tags_come_in_category_then_tag_order() {
        let first = [
            link_bytes(7, 0xa1),
            link_bytes(7, 0xb1),
            link_bytes(7, 0xa2),
        ];
        // The second page repeats a link, as real files do.
        let second = [link_bytes(9, 0xa2), link_bytes(7, 0xa1)];
        let ext = ExtDatabase::from_pdb(&ext_file(&library(), [&first, &second])).unwrap();
        assert_eq!(
            ids(ext.tags_of(track(7))),
            [tag(0xb1), tag(0xa2), tag(0xa1)]
        );
        assert_eq!(ids(ext.tags_of(track(9))), [tag(0xa2)]);
        assert_eq!(ids(ext.tags_of(track(8))), []);
        let tracks: Vec<TrackId> = ext.tagged_tracks().collect();
        assert_eq!(tracks, [track(7), track(9)]);
        assert_eq!(ext.dangling_references().count(), 0);
    }

    #[test]
    fn missing_categories_and_tags_are_dangling_references() {
        let mut tags = library();
        tags.push(tag_bytes(5, 0, 0xc1, 0, b"\x0bLost"));
        // Category 1 is no tag.
        let links = [link_bytes(7, 0xdd), link_bytes(7, 1), link_bytes(9, 0xa1)];
        let ext = ExtDatabase::from_pdb(&ext_file(&tags, [&links, &[]])).unwrap();
        let lost = ext.tag(tag(0xc1)).unwrap();
        assert!(ext.category_of(lost).is_none());
        assert_eq!(ids(ext.tags_of(track(7))), []);
        assert_eq!(ext.tagged_tracks().count(), 2);
        let dangling: Vec<ExtDangling> = ext.dangling_references().collect();
        assert_eq!(
            dangling,
            [
                ExtDangling::TagCategory {
                    tag: tag(0xc1),
                    category: tag(5)
                },
                ExtDangling::LinkTag {
                    track: track(7),
                    tag: tag(1)
                },
                ExtDangling::LinkTag {
                    track: track(7),
                    tag: tag(0xdd)
                },
            ]
        );
    }

    #[test]
    fn identical_repeated_tag_rows_load_once() {
        let mut tags = library();
        tags.extend(library());
        let ext = ExtDatabase::from_pdb(&ext_file(&tags, [&[], &[]])).unwrap();
        assert_eq!(ext.categories().count(), 2);
        assert_eq!(ext.tags_in(tag(1)).count(), 2);
    }

    /// Where the id of the second row of `tags` lies, when the first is 37 bytes long.
    const SECOND_ID_AT: u64 = (LEN + 0x28 + 40 + 20) as u64;

    #[test]
    fn a_repeated_id_with_other_content_is_a_duplicate_id() {
        for second in [
            // Another name.
            tag_bytes(1, 1, 0xa1, 0, b"\x0bCool"),
            // Another position.
            tag_bytes(1, 2, 0xa1, 0, b"\x0bWarm"),
            // A category of the tag's id.
            tag_bytes(0, 1, 0xa1, 1, b"\x0bWarm"),
        ] {
            let tags = [tag_bytes(1, 1, 0xa1, 0, b"\x0bWarm"), second];
            let e = ExtDatabase::from_pdb(&ext_file(&tags, [&[], &[]])).unwrap_err();
            assert_eq!(
                (e.offset, e.context, e.kind),
                (
                    SECOND_ID_AT,
                    "pdb ext tag id",
                    DecodeErrorKind::DuplicateId { id: 0xa1 }
                )
            );
        }
    }

    #[test]
    fn a_tag_without_a_category_is_invalid() {
        let tags = [tag_bytes(0, 0, 0xa1, 0, b"\x0bWarm")];
        let e = ExtDatabase::from_pdb(&ext_file(&tags, [&[], &[]])).unwrap_err();
        assert_eq!(
            (e.offset, e.context, e.kind),
            (
                (LEN + 0x28 + 12) as u64,
                "pdb ext tag category",
                DecodeErrorKind::InvalidValue
            )
        );
    }

    #[test]
    fn row_errors_stop_the_load() {
        let tags = [tag_bytes(0, 0, 0, 1, b"\x0bVibe")];
        let e = ExtDatabase::from_pdb(&ext_file(&tags, [&[], &[]])).unwrap_err();
        assert_eq!(
            (e.offset, e.context),
            ((LEN + 0x28 + 20) as u64, "pdb ext tag id")
        );
        let links = [link_bytes(0, 0xa1)];
        let e = ExtDatabase::from_pdb(&ext_file(&library(), [&[], &links])).unwrap_err();
        assert_eq!(
            (e.offset, e.context),
            ((3 * LEN + 0x28 + 4) as u64, "pdb ext link track")
        );
    }

    #[test]
    fn a_file_without_the_tables_is_empty() {
        let pdb = Pdb::from_bytes(&file(&[], &[])).unwrap();
        let ext = ExtDatabase::from_pdb(&pdb).unwrap();
        assert_eq!(ext.categories().count(), 0);
        assert_eq!(ext.tagged_tracks().count(), 0);
        assert_eq!(ext.dangling_references().count(), 0);
    }
}
