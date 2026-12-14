//! Opens the real sticks in `local-fixtures/` with `Stick` through `DirectorySource`
//! (ADR-024) and reads every track in music terms. Skips a fixture that is missing.
//!
//! Names belong to the user's library, so the tests print counts and shapes only.

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;

use cdj_media::ReadErrorKind;
use cdj_media::stick::{
    ArtworkVariant, DirectorySource, ImageFormat, Issue, PlaylistKind, PlaylistNode, Stick,
};

const FIXTURES: [&str; 3] = ["rekordbox-hw1", "rekordbox-calib16-dedup", "real-stick"];

fn open(stick: &str) -> Option<Stick<DirectorySource>> {
    let root: PathBuf = common::local_fixture(stick)?;
    Some(Stick::open(DirectorySource::new(root)).unwrap_or_else(|e| panic!("{stick}: {e}")))
}

/// The kinds of `issues`, counted.
fn issue_kinds(issues: &[Issue]) -> BTreeMap<&'static str, usize> {
    let mut kinds = BTreeMap::new();
    for issue in issues {
        let kind = match issue {
            Issue::Dangling(_) => "dangling",
            Issue::ExtDangling(_) => "ext dangling",
            Issue::TaggedTrackMissing { .. } => "tagged track missing",
            Issue::Unreadable(_) => "unreadable",
            Issue::UnreachablePlaylist { .. } => "unreachable playlist",
            Issue::BadAudioPath { .. } => "bad audio path",
            _ => "other",
        };
        *kinds.entry(kind).or_insert(0) += 1;
    }
    kinds
}

/// Folders, playlists, entries and the deepest folder level of `nodes`, at `depth`.
fn shape(nodes: &[PlaylistNode], depth: usize) -> (usize, usize, usize, usize) {
    let mut out = (0, 0, 0, depth);
    for node in nodes {
        match &node.kind {
            PlaylistKind::Folder(children) => {
                let (f, p, e, d) = shape(children, depth + 1);
                out = (out.0 + 1 + f, out.1 + p, out.2 + e, out.3.max(d));
            }
            PlaylistKind::Playlist(tracks) => {
                out = (out.0, out.1 + 1, out.2 + tracks.len(), out.3);
            }
            _ => {}
        }
    }
    out
}

/// Every playlist and folder of the database reachable from the root, every entry kept.
#[test]
fn the_playlist_tree_holds_every_playlist_and_entry() {
    for stick_name in FIXTURES {
        let Some(stick) = open(stick_name) else {
            continue;
        };
        let db = stick.database();
        let (folders, playlists, entries, depth) = shape(&stick.playlists(), 0);
        let db_folders = db.playlists().filter(|p| p.is_folder()).count();
        let db_playlists = db.playlists().len() - db_folders;
        let db_entries: usize = db
            .playlists()
            .map(|p| db.playlist_tracks(p.id()).count())
            .sum();
        assert_eq!(
            (folders, playlists, entries),
            (db_folders, db_playlists, db_entries),
            "{stick_name}"
        );
        eprintln!(
            "{stick_name}: {folders} folders, {playlists} playlists, {entries} entries, \
             {depth} folder levels deep"
        );
    }
}

/// Every track with an artwork row gets its image. `rekordbox-calib16-dedup` has each
/// image twice, `c{id}.jpg` and `c{id}_m.jpg`, and every track gets the large JPEG. The
/// other fixtures hold no image files (`artwork_local.rs`), so every read is `Missing`.
#[test]
fn every_track_with_artwork_reads_its_image() {
    for stick_name in FIXTURES {
        let Some(stick) = open(stick_name) else {
            continue;
        };
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for track in stick.database().tracks() {
            if track.artwork_id().is_none() {
                continue;
            }
            let key = match stick.artwork(track.id()) {
                Ok(Some(artwork)) => {
                    assert!(!artwork.bytes.is_empty(), "{stick_name}");
                    format!("{:?} {:?}", artwork.variant, artwork.format)
                }
                Ok(None) => "none".to_owned(),
                Err(e) if matches!(e.kind, ReadErrorKind::Missing) => {
                    assert!(e.path.starts_with("/PIONEER/Artwork/"), "{stick_name}");
                    "missing".to_owned()
                }
                Err(e) => panic!("{stick_name}: {e}"),
            };
            *counts.entry(key).or_insert(0) += 1;
        }
        eprintln!("{stick_name}: artwork {counts:?}");
        let rows = stick
            .database()
            .tracks()
            .filter(|t| t.artwork_id().is_some())
            .count();
        assert!(rows > 0, "{stick_name}");
        let expected = if stick_name == "rekordbox-calib16-dedup" {
            format!("{:?} {:?}", ArtworkVariant::Large, ImageFormat::Jpeg)
        } else {
            "missing".to_owned()
        };
        assert_eq!(counts, BTreeMap::from([(expected, rows)]), "{stick_name}");
    }
}

/// Every track's analysis is found and decodes. On `real-stick` one track's analysis
/// files are missing (`layout::audio_path_tag`), which is a `Missing` error.
#[test]
fn every_tracks_analysis_decodes() {
    for stick_name in FIXTURES {
        let Some(stick) = open(stick_name) else {
            continue;
        };
        let (mut found, mut missing) = (0, 0);
        let (mut beats, mut hot_cues, mut memory_cues) = (0, 0, 0);
        for track in stick.database().tracks() {
            match stick.analysis(track.id()) {
                Ok(Some(analysis)) => {
                    found += 1;
                    beats += usize::from(!analysis.beat_grid.is_empty());
                    hot_cues += analysis.hot_cues.len();
                    memory_cues += analysis.memory_cues.len();
                }
                Ok(None) => panic!("{stick_name}: a track without analysis"),
                Err(e) if matches!(e.kind, ReadErrorKind::Missing) => missing += 1,
                Err(e) => panic!("{stick_name}: {e}"),
            }
        }
        eprintln!(
            "{stick_name}: {found} analyses ({beats} with a grid, {hot_cues} hot cues, \
             {memory_cues} memory cues), {missing} missing"
        );
        let expected_missing = usize::from(stick_name == "real-stick");
        assert_eq!(missing, expected_missing, "{stick_name}");
        assert_eq!(
            found + missing,
            stick.database().tracks().len(),
            "{stick_name}"
        );
    }
}

#[test]
fn every_track_of_every_fixture_reads_as_track_info() {
    for stick_name in FIXTURES {
        let Some(stick) = open(stick_name) else {
            continue;
        };
        let rows = stick.database().tracks().len();
        let tracks: Vec<_> = stick.tracks().collect();
        assert_eq!(tracks.len(), rows, "{stick_name}");
        assert!(rows > 0, "{stick_name}");
        for info in &tracks {
            assert_eq!(stick.track(info.id).as_ref(), Some(info), "{stick_name}");
            // rekordbox records every audio file's path and size.
            assert!(info.audio.path.is_some(), "{stick_name}");
            assert!(info.audio.file_size > 0, "{stick_name}");
            assert!(info.date_added.is_some(), "{stick_name}");
        }
        let with_artwork = stick
            .database()
            .tracks()
            .filter(|t| t.artwork_id().is_some())
            .count();
        let with_tags = tracks.iter().filter(|t| !t.my_tags.is_empty()).count();
        let with_title = tracks.iter().filter(|t| t.title.is_some()).count();
        let with_tempo = tracks.iter().filter(|t| t.tempo.is_some()).count();
        let with_color = tracks.iter().filter(|t| t.color.is_some()).count();
        eprintln!(
            "{stick_name}: {rows} tracks, {with_title} with a title, {with_tempo} with a \
             tempo, {with_color} with a colour, {with_artwork} with artwork, {with_tags} \
             with My Tags; issues {:?}",
            issue_kinds(stick.issues())
        );
    }
}
