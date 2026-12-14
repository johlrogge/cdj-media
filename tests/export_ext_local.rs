//! Types every row of tables 3 and 4 of the real `exportExt.pdb` files in `local-fixtures/`,
//! re-encodes them, and loads each file's My Tags (ADR-023). Skips a fixture that is missing.
//!
//! Tag names and track ids belong to the user's library, so the tests print counts only.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use cdj_media::pdb::ext::{ExtDatabase, ExtTable, MyTag, TagKind, TagRow, TrackTagRow};
use cdj_media::pdb::{Database, Pdb, TrackId};

/// Each fixture, with its distinct (track, tag) links and the tracks they name.
const FIXTURES: [(&str, usize, usize); 4] = [
    ("real-stick", 90, 32),
    ("rekordbox-hw1", 1, 1),
    ("rekordbox-ronas", 0, 0),
    ("rekordbox-calib16-dedup", 0, 0),
];

fn load(stick: &str, file: &str) -> Option<Pdb> {
    let path = common::local_fixture(&format!("{stick}/PIONEER/rekordbox/{file}"))?;
    let bytes = std::fs::read(&path).expect("read the file");
    Some(Pdb::from_bytes(&bytes).expect("decode the file"))
}

/// The pages of `table`, along its chain.
fn pages(pdb: &Pdb, table: ExtTable) -> impl Iterator<Item = &cdj_media::pdb::Page> {
    let pointer = pdb
        .tables()
        .iter()
        .find(|p| p.raw_type() == table.to_u32())
        .expect("the table");
    pdb.pages_of(pointer)
}

#[test]
fn every_tag_and_link_row_decodes_and_re_encodes_identically() {
    for (stick, _, _) in FIXTURES {
        let Some(pdb) = load(stick, "exportExt.pdb") else {
            continue;
        };
        let (mut categories, mut tags, mut links) = (0, 0, 0);
        for page in pages(&pdb, ExtTable::Tags) {
            for raw in page.rows() {
                let row = TagRow::decode(&raw)
                    .unwrap_or_else(|e| panic!("{stick} page {}: {e}", page.page_index()));
                let bytes = row.encode().expect("encode");
                assert_eq!(bytes, raw.bytes()[..bytes.len()], "{stick}");
                // The constant fields of ADR-023's table.
                let constants = (
                    row.subtype(),
                    row.unknown1(),
                    row.unknown2(),
                    row.unknown3(),
                    row.unknown4().as_str(),
                );
                assert_eq!(constants, (0x0680, 0, 0, 3, ""), "{stick}");
                match row.kind() {
                    TagKind::Category => {
                        categories += 1;
                        assert_eq!((row.flags(), row.category()), (0x0100_0000, None));
                    }
                    TagKind::Tag => {
                        tags += 1;
                        assert_eq!(row.flags(), 0, "{stick}");
                        assert!(row.category().is_some(), "{stick}");
                    }
                }
            }
        }
        for page in pages(&pdb, ExtTable::TrackTags) {
            for raw in page.rows() {
                let row = TrackTagRow::decode(&raw)
                    .unwrap_or_else(|e| panic!("{stick} page {}: {e}", page.page_index()));
                let bytes = row.encode().expect("encode");
                assert_eq!(bytes, raw.bytes()[..bytes.len()], "{stick}");
                assert_eq!((row.unknown1(), row.unknown2()), (0, 3), "{stick}");
                links += 1;
            }
        }
        eprintln!("{stick}: {categories} category rows, {tags} tag rows, {links} link rows");
        assert_eq!((categories, tags), (4, 20), "{stick}");
    }
}

/// rekordbox's My Tags, rebuilt through the public building API: every category in position
/// order, then each category's tags in position order, then every link.
fn rebuild(theirs: &ExtDatabase) -> ExtDatabase {
    let mut ours = ExtDatabase::new();
    for c in theirs.categories() {
        ours.find_or_insert_category(c.name())
            .expect("insert a category");
    }
    let tag_of = |ours: &mut ExtDatabase, tag: &MyTag| {
        let category = theirs.category_of(tag).expect("the tag's category");
        let category = ours.find_or_insert_category(category.name()).unwrap();
        ours.find_or_insert_tag(category, tag.name())
            .expect("insert a tag")
    };
    for c in theirs.categories() {
        for tag in theirs.tags_in(c.id()) {
            tag_of(&mut ours, tag);
        }
    }
    for track in theirs.tagged_tracks() {
        for tag in theirs.tags_of(track) {
            let id = tag_of(&mut ours, tag);
            ours.tag_track(track, id);
        }
    }
    ours
}

/// Each table 3 row's (category name or "", name) and id.
fn ids_by_name(ext: &ExtDatabase) -> BTreeMap<(String, String), u32> {
    let mut out = BTreeMap::new();
    for c in ext.categories() {
        out.insert((String::new(), c.name().to_owned()), c.id().get());
        for t in ext.tags_in(c.id()) {
            out.insert((c.name().to_owned(), t.name().to_owned()), t.id().get());
        }
    }
    out
}

/// Our ids, mapped to rekordbox's by (category, name).
fn id_map(ours: &ExtDatabase, theirs: &ExtDatabase) -> BTreeMap<u32, u32> {
    let theirs = ids_by_name(theirs);
    ids_by_name(ours)
        .into_iter()
        .map(|(key, id)| (id, theirs[&key]))
        .collect()
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

/// Offsets of a tag row's `category` and `id`, and of a link row's `tag`.
const TAG_CATEGORY_AT: usize = 12;
const TAG_ID_AT: usize = 20;
const LINK_TAG_AT: usize = 8;

/// Replaces the u32 id at `at` with its mapping (0 stays 0).
fn map_id(bytes: &mut [u8], at: usize, map: &BTreeMap<u32, u32>) {
    let id = u32_at(bytes, at);
    let mapped = if id == 0 { 0 } else { map[&id] };
    bytes[at..at + 4].copy_from_slice(&mapped.to_le_bytes());
}

/// `rows` with `index_shift` (bytes 2..4) zeroed, sorted.
fn unshifted(rows: &[Vec<u8>]) -> Vec<Vec<u8>> {
    let mut rows: Vec<Vec<u8>> = rows
        .iter()
        .map(|r| {
            let mut r = r.clone();
            r[2..4].fill(0);
            r
        })
        .collect();
    rows.sort();
    rows
}

/// The encoded table 3 rows, in chain order.
fn tag_rows(pdb: &Pdb) -> Vec<Vec<u8>> {
    pages(pdb, ExtTable::Tags)
        .flat_map(|p| p.rows())
        .map(|raw| TagRow::decode(&raw).unwrap().encode().unwrap())
        .collect()
}

/// The (track, tag) links of table 4, as a set.
fn link_set(pdb: &Pdb) -> BTreeSet<(u32, u32)> {
    pages(pdb, ExtTable::TrackTags)
        .flat_map(|p| p.rows())
        .map(|raw| TrackTagRow::decode(&raw).unwrap())
        .map(|row| (row.track().get(), row.tag().get()))
        .collect()
}

/// The table 7 row: its page's heap up to `used_size`.
fn table_7(pdb: &Pdb) -> Vec<u8> {
    let page = pages(pdb, ExtTable::from_u32(7))
        .nth(1)
        .expect("a data page");
    let row = page.rows().next().expect("the row");
    row.bytes()[..usize::from(page.used_size())].to_vec()
}

/// The gate of ADR-023: rekordbox's My Tags, rebuilt through the public API and written
/// with `to_pdb`, give rekordbox's file header and table pointer shape, its table 3 rows in
/// order with every field identical but the ids, its table 7 row, and its set of links.
/// rekordbox repeats link rows across pages on the real stick; we write each once.
#[test]
fn rebuilt_tags_give_rekordboxs_rows() {
    for (stick, links, _) in FIXTURES {
        let Some(their_pdb) = load(stick, "exportExt.pdb") else {
            continue;
        };
        let theirs = ExtDatabase::from_pdb(&their_pdb).unwrap();
        let ours = rebuild(&theirs);
        let bytes = ours.to_pdb().unwrap().to_bytes().unwrap();
        let our_pdb = Pdb::from_bytes(&bytes).unwrap();
        assert_eq!(ExtDatabase::from_pdb(&our_pdb).unwrap(), ours, "{stick}");
        let map = id_map(&ours, &theirs);

        // (a) The header, and the table pointers' types and first pages.
        let header = |p: &Pdb| (p.unknown1(), p.len_page(), p.unknown3(), p.tables().len());
        assert_eq!(header(&our_pdb), header(&their_pdb), "{stick}");
        let shape = |p: &Pdb| -> Vec<(u32, u32)> {
            p.tables()
                .iter()
                .map(|t| (t.raw_type(), t.first_page()))
                .collect()
        };
        assert_eq!(shape(&our_pdb), shape(&their_pdb), "{stick}");

        // (b) Table 3, row by row, after mapping our ids to rekordbox's.
        let mut rows = tag_rows(&our_pdb);
        for row in &mut rows {
            map_id(row, TAG_CATEGORY_AT, &map);
            map_id(row, TAG_ID_AT, &map);
        }
        let their_rows = tag_rows(&their_pdb);
        let edited = pages(&their_pdb, ExtTable::Tags)
            .any(|p| usize::from(p.num_row_offsets()) != p.rows().count());
        // The fresh export, the golden master, takes the strict path.
        assert!(stick != "rekordbox-hw1" || !edited);
        if edited {
            // rekordbox rewrote rows in place (the real stick: 76 slots, 24 present), so
            // the order of its present rows and their slot-derived `index_shift` keep the
            // edit history, which positions don't. The rows are the same otherwise.
            assert_eq!(unshifted(&rows), unshifted(&their_rows), "{stick}");
        } else {
            assert_eq!(rows, their_rows, "{stick}: table 3 rows, in order");
        }

        // (c) Table 7.
        assert_eq!(table_7(&our_pdb), table_7(&their_pdb), "{stick}");

        // (d) The links, as sets.
        let ours_mapped: BTreeSet<(u32, u32)> = link_set(&our_pdb)
            .into_iter()
            .map(|(track, tag)| (track, map[&tag]))
            .collect();
        let their_links = link_set(&their_pdb);
        assert_eq!(their_links.len(), links, "{stick}");
        assert_eq!(ours_mapped, their_links, "{stick}");
        eprintln!("{stick}: gate passed");
    }
}

/// The whole file of a fresh export (`rekordbox-hw1`) against ours, page by page, with the
/// ids of our table 3 and 4 rows mapped to rekordbox's: identical, every page and the
/// header, but for the header's `sequence`. Ours is one more than the highest page
/// `sequence` (4), as `export.pdb`'s writer does; rekordbox's is 7. rekordbox's is 4 more
/// than its highest page `sequence` here and in `rekordbox-ronas`, but 6 more in
/// `rekordbox-calib16` and 2 more in `rekordbox-calib16-dedup`, so no rule is known.
#[test]
fn rebuilt_hw1_file_is_rekordboxs_page_for_page() {
    let Some(their_pdb) = load("rekordbox-hw1", "exportExt.pdb") else {
        return;
    };
    let theirs = ExtDatabase::from_pdb(&their_pdb).unwrap();
    let ours = rebuild(&theirs);
    let our_pdb = ours.to_pdb().unwrap();
    let map = id_map(&ours, &theirs);
    let header = |p: &Pdb| {
        let pointers: Vec<[u32; 4]> = p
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
        (
            (p.unknown1(), p.len_page(), p.unknown2(), p.unknown3()),
            (p.page_count(), p.next_unused_page()),
            p.header_tail().to_vec(),
            pointers,
        )
    };
    let mut differences = Vec::new();
    if header(&our_pdb) != header(&their_pdb) {
        differences.push(format!(
            "header: ours {:?}\n  theirs {:?}",
            header(&our_pdb),
            header(&their_pdb)
        ));
    }
    assert_eq!((our_pdb.sequence(), their_pdb.sequence()), (4, 7));
    let count = u32::try_from(our_pdb.page_count().max(their_pdb.page_count())).unwrap();
    for i in 1..count {
        let page_bytes = |p: &Pdb, mapped: bool| -> Option<Vec<u8>> {
            if let Some(page) = p.page(i) {
                let mut bytes = page.to_bytes().unwrap();
                if mapped {
                    for raw in page.rows() {
                        let at = 0x28 + usize::from(raw.offset());
                        match ExtTable::from_u32(page.raw_type()) {
                            ExtTable::Tags => {
                                map_id(&mut bytes, at + TAG_CATEGORY_AT, &map);
                                map_id(&mut bytes, at + TAG_ID_AT, &map);
                            }
                            ExtTable::TrackTags => map_id(&mut bytes, at + LINK_TAG_AT, &map),
                            _ => {}
                        }
                    }
                }
                return Some(bytes);
            }
            p.unchained_page(i).map(<[u8]>::to_vec)
        };
        let (a, b) = (page_bytes(&our_pdb, true), page_bytes(&their_pdb, false));
        if a != b {
            let header = |x: &Option<Vec<u8>>| x.as_ref().map(|x| x[..0x28].to_vec());
            differences.push(format!(
                "page {i}: ours {:02x?}\n  theirs {:02x?}",
                header(&a),
                header(&b)
            ));
        }
    }
    assert!(
        differences.is_empty(),
        "{} differences:\n{}",
        differences.len(),
        differences.join("\n")
    );
}

#[test]
fn every_fixture_loads_its_tags_and_links() {
    for (stick, expected_links, expected_tracks) in FIXTURES {
        let Some(pdb) = load(stick, "exportExt.pdb") else {
            continue;
        };
        let ext = ExtDatabase::from_pdb(&pdb).expect("load the tags");
        let categories: Vec<_> = ext.categories().collect();
        let tags: usize = categories.iter().map(|c| ext.tags_in(c.id()).count()).sum();
        let tracks: Vec<TrackId> = ext.tagged_tracks().collect();
        let links: usize = tracks.iter().map(|&t| ext.tags_of(t).len()).sum();
        let dangling = ext.dangling_references().count();
        eprintln!(
            "{stick}: {} categories, {tags} tags, {links} links over {} tracks, {dangling} \
             dangling",
            categories.len(),
            tracks.len()
        );
        assert_eq!((categories.len(), tags), (4, 20), "{stick}");
        assert_eq!(
            (links, tracks.len()),
            (expected_links, expected_tracks),
            "{stick}"
        );
        assert_eq!(dangling, 0, "{stick}");
        // Categories and each category's tags come in position order.
        let positions: Vec<u32> = categories.iter().map(|c| c.position()).collect();
        assert!(positions.is_sorted(), "{stick}");
        for category in &categories {
            let positions: Vec<u32> = ext.tags_in(category.id()).map(|t| t.position()).collect();
            assert!(positions.is_sorted(), "{stick}");
        }
        // Every linked track is a track of the stick's export.pdb.
        let export = load(stick, "export.pdb").expect("the stick's export.pdb");
        let db = Database::from_pdb(&export).expect("load export.pdb");
        let missing: BTreeSet<TrackId> = tracks
            .iter()
            .copied()
            .filter(|&t| db.track(t).is_none())
            .collect();
        assert_eq!(
            missing.len(),
            0,
            "{stick}: linked tracks missing from export.pdb"
        );
    }
}
