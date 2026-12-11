//! Types every row of tables 3 and 4 of the real `exportExt.pdb` files in `local-fixtures/`,
//! re-encodes them, and loads each file's My Tags (ADR-023). Skips a fixture that is missing.
//!
//! Tag names and track ids belong to the user's library, so the tests print counts only.

mod common;

use std::collections::BTreeSet;

use cdj_media::pdb::ext::{ExtDatabase, ExtTable, TagKind, TagRow, TrackTagRow};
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
