//! The domain model of an `exportExt.pdb`: My Tag categories, tags, and the tags of each
//! track (ADR-023).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::super::writer::{ExtRow, ExtSchema, write_file};
use super::super::{Page, Pdb, RawRow, TagId, TrackId};
use super::{ExtTable, TagKind, TagRow, TrackTagRow};
use crate::error::{DecodeError, DecodeErrorKind, EncodeError};

/// The page length of a written `exportExt.pdb`, as in rekordbox's.
const PAGE_LEN: usize = 4096;
const CTX_NAME: &str = "pdb ext tag name";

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

impl fmt::Display for ExtDangling {
    /// `tag 193 names a missing category 5`, or `track 3 names a missing tag 57005`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TagCategory { tag, category } => write!(
                f,
                "tag {} names a missing category {}",
                tag.get(),
                category.get()
            ),
            Self::LinkTag { track, tag } => {
                write!(f, "track {} names a missing tag {}", track.get(), tag.get())
            }
        }
    }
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
///
/// A database is read from a file with [`from_pdb`](Self::from_pdb), or built from
/// [`new`](Self::new) with [`find_or_insert_category`](Self::find_or_insert_category),
/// [`find_or_insert_tag`](Self::find_or_insert_tag) and [`tag_track`](Self::tag_track), and
/// written with [`to_pdb`](Self::to_pdb).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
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
    /// An empty database: no categories, no tags, no links.
    pub fn new() -> Self {
        Self::default()
    }

    /// The id of the category named `name` (matched exactly), inserted at the next
    /// position among the categories if there is none.
    ///
    /// Ids are allocated by the builder, one more than the highest id the database knows
    /// (categories, tags and linked tags alike), so a fresh database's first categories
    /// get 1, 2, … as rekordbox's do. They are not rekordbox's tag ids, which look random
    /// (ADR-023).
    ///
    /// # Errors
    ///
    /// Nothing is inserted on error:
    /// - [`EncodeError::ValueOutOfRange`] (`"pdb ext tag name"`) for an empty name;
    /// - [`EncodeError::LengthOverflow`] for a name too long for its row;
    /// - [`EncodeError::ValueOutOfRange`] when no id or position is left.
    pub fn find_or_insert_category(&mut self, name: &str) -> Result<TagId, EncodeError> {
        check_name(name)?;
        if let Some(found) = self.categories.values().find(|c| c.name == name) {
            return Ok(found.id);
        }
        let id = self.next_id()?;
        let position = next_position(self.categories.values().map(|c| c.position))?;
        TagRow::new_category(id, name, position).encode()?;
        let name = name.to_owned();
        let category = MyTagCategory { id, name, position };
        self.categories.insert(id.get(), category);
        Ok(id)
    }

    /// The id of the tag named `name` (matched exactly) in category `category`, inserted
    /// at the next position within the category if there is none. Ids are allocated as for
    /// [`find_or_insert_category`](Self::find_or_insert_category).
    ///
    /// # Errors
    ///
    /// Nothing is inserted on error:
    /// - [`EncodeError::ValueOutOfRange`] (`"pdb ext tag category"`) when `category` is not
    ///   a category of the database;
    /// - the errors of [`find_or_insert_category`](Self::find_or_insert_category).
    pub fn find_or_insert_tag(
        &mut self,
        category: TagId,
        name: &str,
    ) -> Result<TagId, EncodeError> {
        check_name(name)?;
        if !self.categories.contains_key(&category.get()) {
            return Err(EncodeError::ValueOutOfRange {
                context: "pdb ext tag category",
            });
        }
        let mut in_category = self.tags.values().filter(|t| t.category == category);
        if let Some(found) = in_category.clone().find(|t| t.name == name) {
            return Ok(found.id);
        }
        let position = next_position(in_category.by_ref().map(|t| t.position))?;
        let id = self.next_id()?;
        TagRow::new_tag(id, category, name, position).encode()?;
        let name = name.to_owned();
        let tag = MyTag {
            id,
            category,
            name,
            position,
        };
        self.tags.insert(id.get(), tag);
        Ok(id)
    }

    /// Tags `track` with `tag`. Tagging a track with a tag it has changes nothing. A tag
    /// that is not a tag of the database is a dangling reference, which
    /// [`to_pdb`](Self::to_pdb) refuses.
    pub fn tag_track(&mut self, track: TrackId, tag: TagId) {
        self.links.entry(track).or_default().insert(tag.get());
    }

    /// Writes the database as a fresh `exportExt.pdb` with 4,096-byte pages (ADR-023):
    /// 9 tables of types 0 to 8, table 3 holding each category, in position order, followed
    /// by its tags in position order, table 4 each link once, by track id and in
    /// [`tags_of`](Self::tags_of) order, and table 7 rekordbox's one row. The other tables
    /// are empty.
    ///
    /// # Errors
    ///
    /// - [`EncodeError::ExtDanglingReference`] for the first of the
    ///   [`dangling_references`](Self::dangling_references): a written file has none;
    /// - the errors of the rows and the page writer.
    pub fn to_pdb(&self) -> Result<Pdb, EncodeError> {
        if let Some(dangling) = self.dangling_references().next() {
            return Err(EncodeError::ExtDanglingReference(dangling));
        }
        let mut rows = Vec::new();
        for c in self.categories() {
            rows.push(ExtRow::Tag(TagRow::new_category(c.id, &c.name, c.position)));
            for t in self.tags_in(c.id) {
                let row = TagRow::new_tag(t.id, t.category, &t.name, t.position);
                rows.push(ExtRow::Tag(row));
            }
        }
        for track in self.tagged_tracks() {
            for tag in self.tags_of(track) {
                rows.push(ExtRow::Link(TrackTagRow::new(track, tag.id)));
            }
        }
        write_file::<ExtSchema>(PAGE_LEN, rows)
    }

    /// One more than the highest id of a category, a tag or a linked tag.
    fn next_id(&self) -> Result<TagId, EncodeError> {
        let linked = self.links.values().flatten();
        let highest = self
            .categories
            .keys()
            .chain(self.tags.keys())
            .chain(linked)
            .copied()
            .max()
            .unwrap_or(0);
        highest
            .checked_add(1)
            .and_then(TagId::new)
            .ok_or(EncodeError::ValueOutOfRange {
                context: "pdb ext tag id",
            })
    }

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

/// Refuses an empty name.
fn check_name(name: &str) -> Result<(), EncodeError> {
    if name.is_empty() {
        return Err(EncodeError::ValueOutOfRange { context: CTX_NAME });
    }
    Ok(())
}

/// One more than the highest of `positions`, or 0 for none.
fn next_position(positions: impl Iterator<Item = u32>) -> Result<u32, EncodeError> {
    match positions.max() {
        None => Ok(0),
        Some(highest) => highest.checked_add(1).ok_or(EncodeError::ValueOutOfRange {
            context: "pdb ext tag position",
        }),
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
    use crate::error::EncodeError;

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

    /// Categories "Mood" and "Vibe"; tags "Dark" and "Warm" in Vibe, "Peak" in Mood;
    /// track 7 tagged Warm, Peak and Dark, track 9 Dark.
    fn built() -> ExtDatabase {
        let mut ext = ExtDatabase::new();
        let mood = ext.find_or_insert_category("Mood").unwrap();
        let vibe = ext.find_or_insert_category("Vibe").unwrap();
        let dark = ext.find_or_insert_tag(vibe, "Dark").unwrap();
        let warm = ext.find_or_insert_tag(vibe, "Warm").unwrap();
        let peak = ext.find_or_insert_tag(mood, "Peak").unwrap();
        for (t, tag) in [(7, warm), (7, peak), (7, dark), (9, dark)] {
            ext.tag_track(track(t), tag);
        }
        ext
    }

    /// (category name, position), and each category's (tag name, position).
    type Shape = Vec<((String, u32), Vec<(String, u32)>)>;

    fn shape(ext: &ExtDatabase) -> Shape {
        ext.categories()
            .map(|c| {
                let tags = ext
                    .tags_in(c.id())
                    .map(|t| (t.name().to_owned(), t.position()))
                    .collect();
                ((c.name().to_owned(), c.position()), tags)
            })
            .collect()
    }

    fn names(ext: &ExtDatabase, track: TrackId) -> Vec<&str> {
        ext.tags_of(track).into_iter().map(MyTag::name).collect()
    }

    #[test]
    fn a_new_database_is_empty() {
        let ext = ExtDatabase::new();
        assert_eq!(ext, ExtDatabase::default());
        assert_eq!(ext.categories().count(), 0);
        assert_eq!(ext.tagged_tracks().count(), 0);
    }

    #[test]
    fn categories_and_tags_take_the_next_position_and_are_found_by_exact_name() {
        let mut ext = built();
        let s = |name: &str, position| (name.to_owned(), position);
        assert_eq!(
            shape(&ext),
            [
                (s("Mood", 0), vec![s("Peak", 0)]),
                (s("Vibe", 1), vec![s("Dark", 0), s("Warm", 1)]),
            ]
        );
        let vibe = ext.find_or_insert_category("Vibe").unwrap();
        assert_eq!(ext.category(vibe).map(MyTagCategory::name), Some("Vibe"));
        let dark = ext.find_or_insert_tag(vibe, "Dark").unwrap();
        assert_eq!(ext.tag(dark).map(MyTag::name), Some("Dark"));
        assert_eq!(ext.categories().count(), 2);
        // Names are matched exactly, and only within their category.
        let mood = ext.find_or_insert_category("Mood").unwrap();
        let other = ext.find_or_insert_tag(mood, "Dark").unwrap();
        assert_ne!(other, dark);
        assert_ne!(ext.find_or_insert_category("vibe").unwrap(), vibe);
        assert_eq!(ext.categories().count(), 3);
        assert_eq!(ext.tag(other).map(MyTag::position), Some(1));
    }

    #[test]
    fn ids_are_allocated_in_order_and_never_reused_across_kinds() {
        let ext = built();
        let mut all: Vec<u32> = ext.categories().map(|c| c.id().get()).collect();
        for c in ext.categories() {
            all.extend(ext.tags_in(c.id()).map(|t| t.id().get()));
        }
        all.sort_unstable();
        assert_eq!(all, [1, 2, 3, 4, 5]);
    }

    #[test]
    fn tagging_a_track_twice_keeps_one_link() {
        let mut ext = built();
        let dark = ext.tags_of(track(9))[0].id();
        ext.tag_track(track(9), dark);
        assert_eq!(names(&ext, track(9)), ["Dark"]);
        assert_eq!(names(&ext, track(7)), ["Peak", "Dark", "Warm"]);
    }

    #[test]
    fn empty_and_too_long_names_and_unknown_categories_are_refused() {
        let mut ext = built();
        let vibe = ext.find_or_insert_category("Vibe").unwrap();
        let name = EncodeError::ValueOutOfRange {
            context: "pdb ext tag name",
        };
        assert_eq!(ext.find_or_insert_category(""), Err(name.clone()));
        assert_eq!(ext.find_or_insert_tag(vibe, ""), Err(name));
        let long = "x".repeat(250);
        let overflow = Err(EncodeError::LengthOverflow {
            context: "pdb ext tag string offset",
        });
        assert_eq!(ext.find_or_insert_category(&long), overflow);
        assert_eq!(ext.find_or_insert_tag(vibe, &long), overflow);
        let peak = ext.tags_of(track(7))[0].id();
        assert_eq!(
            ext.find_or_insert_tag(peak, "Cool"),
            Err(EncodeError::ValueOutOfRange {
                context: "pdb ext tag category"
            })
        );
        assert_eq!(ext, built(), "nothing refused was inserted");
    }

    #[test]
    fn a_built_database_round_trips_through_a_file() {
        let ext = built();
        let pdb = ext.to_pdb().unwrap();
        let bytes = pdb.to_bytes().unwrap();
        let read = ExtDatabase::from_pdb(&Pdb::from_bytes(&bytes).unwrap()).unwrap();
        assert_eq!(read, ext);
        assert_eq!(shape(&read), shape(&ext));
        assert_eq!(names(&read, track(7)), ["Peak", "Dark", "Warm"]);
        assert_eq!(pdb.tables().len(), 9);
        let empty = ExtDatabase::new().to_pdb().unwrap().to_bytes().unwrap();
        let read = ExtDatabase::from_pdb(&Pdb::from_bytes(&empty).unwrap()).unwrap();
        assert_eq!(read, ExtDatabase::new());
    }

    #[test]
    fn a_written_file_is_laid_out_as_a_fresh_rekordbox_export() {
        // rekordbox writes table 7 when it creates the file (sequence 1, as the index
        // pages), then the tags (2), then the links (3), and hands out the empty
        // candidates in that order from page 19, after the last table page, 17.
        let pdb = built().to_pdb().unwrap();
        let pointers: Vec<[u32; 4]> = pdb
            .tables()
            .iter()
            .map(|t| {
                [
                    t.raw_type(),
                    t.empty_candidate(),
                    t.first_page(),
                    t.last_page(),
                ]
            })
            .collect();
        let expected: Vec<[u32; 4]> = (0..9)
            .map(|t| match t {
                3 => [3, 20, 7, 8],
                4 => [4, 21, 9, 10],
                7 => [7, 19, 15, 16],
                t => [t, 2 * t + 2, 2 * t + 1, 2 * t + 1],
            })
            .collect();
        assert_eq!(pointers, expected);
        let sequences: Vec<(u32, u32)> = (1..18)
            .filter_map(|i| pdb.page(i))
            .map(|p| (p.page_index(), p.sequence()))
            .filter(|&(_, s)| s != 1)
            .collect();
        assert_eq!(sequences, [(8, 2), (10, 3)]);
        assert_eq!(pdb.page(16).map(Page::sequence), Some(1));
        assert_eq!(
            (pdb.page_count(), pdb.next_unused_page(), pdb.sequence()),
            (18, 22, 4)
        );
    }

    #[test]
    fn dangling_references_are_refused() {
        let mut ext = built();
        ext.tag_track(track(3), tag(0xdead));
        assert_eq!(
            ext.to_pdb().map(drop),
            Err(EncodeError::ExtDanglingReference(ExtDangling::LinkTag {
                track: track(3),
                tag: tag(0xdead)
            }))
        );
        let mut tags = library();
        tags.push(tag_bytes(5, 0, 0xc1, 0, b"\x0bLost"));
        let loaded = ExtDatabase::from_pdb(&ext_file(&tags, [&[], &[]])).unwrap();
        let e = loaded.to_pdb().map(drop).unwrap_err();
        assert_eq!(
            e,
            EncodeError::ExtDanglingReference(ExtDangling::TagCategory {
                tag: tag(0xc1),
                category: tag(5)
            })
        );
        assert_eq!(
            e.to_string(),
            "dangling reference: tag 193 names a missing category 5"
        );
        let link = ExtDangling::LinkTag {
            track: track(3),
            tag: tag(0xdead),
        };
        assert_eq!(link.to_string(), "track 3 names a missing tag 57005");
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
