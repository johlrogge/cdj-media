use std::collections::BTreeMap;
use std::io;

use super::*;
use crate::encoding::Bpm;
use crate::export::{AudioFormat, Export, ExportBuilder, ExportDate, MyTagName, NewTrack};
use crate::layout::ArtworkPath;
use crate::pdb::ext::{TagRow, TrackTagRow};
use crate::pdb::{
    ArtistId, ColorId, ExportRow, ExtRow, ExtSchema, FileType, PlaylistId, TagId,
    Track as TrackRow, TrackFields, write_file, write_pdb,
};

fn date() -> ExportDate {
    ExportDate::new(2026, 12, 14).unwrap()
}

fn id(raw: u32) -> TrackId {
    TrackId::new(raw).unwrap()
}

/// A track with only what a file needs.
fn track(artist: &str, album: &str, file_name: &str) -> NewTrack {
    NewTrack {
        title: "Title".into(),
        artist: artist.into(),
        album: album.into(),
        file_name: file_name.into(),
        file_size: 12_345_678,
        frames: 8_908_156,
        sample_rate: 44_100,
        sample_depth: 16,
        bitrate: 1_411,
        ..NewTrack::default()
    }
}

fn tag(category: &str, name: &str) -> MyTagName {
    MyTagName {
        category: category.into(),
        name: name.into(),
    }
}

/// Every file of `export`, as a map a test can change.
fn files(export: &Export) -> BTreeMap<StickPath, Vec<u8>> {
    export
        .files()
        .map(|(path, bytes)| (path.clone(), bytes.to_vec()))
        .collect()
}

/// An `export.pdb` of `rows` as written, references unchecked.
fn pdb_bytes(rows: Vec<ExportRow>) -> Vec<u8> {
    write_pdb(4096, rows).unwrap().to_bytes().unwrap()
}

/// A track row of `id` with `fields`.
fn track_row(raw: u32, fields: TrackFields) -> ExportRow {
    ExportRow::Track(TrackRow::new(id(raw), fields).unwrap())
}

/// A source whose every read fails.
#[derive(Debug)]
struct Failing;

impl StickSource for Failing {
    fn read(&self, _path: &StickPath) -> io::Result<Option<Vec<u8>>> {
        Err(io::Error::other("disk on fire"))
    }
}

/// Compiles only if the reader's public types can cross threads.
#[test]
fn the_readers_types_are_send_and_sync() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Stick<DirectorySource>>();
    send_sync::<TrackInfo>();
    send_sync::<Issue>();
    send_sync::<ReadError>();
    send_sync::<TrackAnalysis>();
    send_sync::<Artwork>();
}

// --- Stage 2: open, issues -------------------------------------------------------------

#[test]
fn a_stick_without_export_pdb_does_not_open() {
    let empty: BTreeMap<StickPath, Vec<u8>> = BTreeMap::new();
    let err = Stick::open(empty).unwrap_err();
    assert!(matches!(err.kind, ReadErrorKind::Missing), "{err:?}");
    assert_eq!(err.path, "/PIONEER/rekordbox/export.pdb");
}

#[test]
fn a_failing_source_does_not_open() {
    let err = Stick::open(Failing).unwrap_err();
    assert!(matches!(err.kind, ReadErrorKind::Io(_)), "{err:?}");
    assert_eq!(err.path, "/PIONEER/rekordbox/export.pdb");
}

#[test]
fn an_export_pdb_that_does_not_decode_does_not_open() {
    let garbage = BTreeMap::from([(export_pdb_path(), vec![1, 2, 3])]);
    let err = Stick::open(garbage).unwrap_err();
    assert!(matches!(err.kind, ReadErrorKind::Decode(_)), "{err:?}");
    assert_eq!(err.path, "/PIONEER/rekordbox/export.pdb");
    // Two records of one id.
    let rows = vec![
        track_row(3, TrackFields::default()),
        track_row(3, TrackFields::default()),
    ];
    let twice = BTreeMap::from([(export_pdb_path(), pdb_bytes(rows))]);
    let err = Stick::open(twice).unwrap_err();
    assert!(matches!(err.kind, ReadErrorKind::Decode(_)), "{err:?}");
}

#[test]
fn an_export_opens_with_its_databases_and_no_issues() {
    let mut builder = ExportBuilder::new(date());
    let tagged = NewTrack {
        my_tags: vec![tag("Genre", "Techno")],
        ..track("A", "B", "1.aiff")
    };
    let first = builder.add_track(tagged).unwrap();
    let export = builder.build().unwrap();
    let stick = Stick::open(&export).unwrap();
    assert!(stick.issues().is_empty(), "{:?}", stick.issues());
    assert_eq!(stick.database().tracks().len(), 1);
    assert!(stick.database().track(first).is_some());
    let names: Vec<&str> = stick
        .ext_database()
        .tags_of(first)
        .into_iter()
        .map(|t| t.name())
        .collect();
    assert_eq!(names, ["Techno"]);
    assert!(std::ptr::eq(*stick.source(), &export));
}

#[test]
fn a_stick_without_export_ext_pdb_has_no_tags_and_no_issue() {
    let mut builder = ExportBuilder::new(date());
    builder.add_track(track("A", "B", "1.aiff")).unwrap();
    let export = builder.build().unwrap();
    assert!(export.file(&export_ext_pdb_path()).is_none());
    let stick = Stick::open(export).unwrap();
    assert!(stick.issues().is_empty(), "{:?}", stick.issues());
    assert_eq!(stick.ext_database(), &ExtDatabase::new());
}

#[test]
fn an_export_ext_pdb_that_does_not_decode_is_an_issue_and_no_tags() {
    let mut builder = ExportBuilder::new(date());
    let tagged = NewTrack {
        my_tags: vec![tag("Genre", "Techno")],
        ..track("A", "B", "1.aiff")
    };
    builder.add_track(tagged).unwrap();
    let mut files = files(&builder.build().unwrap());
    files.insert(export_ext_pdb_path(), vec![9; 10]);
    let stick = Stick::open(files).unwrap();
    assert_eq!(stick.ext_database(), &ExtDatabase::new());
    let [Issue::Unreadable(err)] = stick.issues() else {
        panic!("one unreadable file: {:?}", stick.issues());
    };
    assert_eq!(err.path, "/PIONEER/rekordbox/exportExt.pdb");
    assert!(matches!(err.kind, ReadErrorKind::Decode(_)), "{err:?}");
}

#[test]
fn an_export_ext_pdb_that_fails_to_read_is_an_issue() {
    /// A stick whose `exportExt.pdb` can't be read.
    #[derive(Debug)]
    struct ExtFails(BTreeMap<StickPath, Vec<u8>>);
    impl StickSource for ExtFails {
        fn read(&self, path: &StickPath) -> io::Result<Option<Vec<u8>>> {
            if *path == export_ext_pdb_path() {
                return Err(io::Error::other("bad sector"));
            }
            self.0.read(path)
        }
    }
    let export = ExportBuilder::new(date()).build().unwrap();
    let stick = Stick::open(ExtFails(files(&export))).unwrap();
    let [Issue::Unreadable(err)] = stick.issues() else {
        panic!("one unreadable file: {:?}", stick.issues());
    };
    assert_eq!(err.path, "/PIONEER/rekordbox/exportExt.pdb");
    assert!(matches!(err.kind, ReadErrorKind::Io(_)), "{err:?}");
}

/// The name of track `id`.
fn track_name(raw: u32, title: Option<&str>, artist: Option<&str>) -> TrackName {
    TrackName {
        id: id(raw),
        title: title.map(str::to_owned),
        artist: artist.map(str::to_owned),
    }
}

#[test]
fn dangling_references_and_tags_of_missing_tracks_are_issues() {
    let fields = TrackFields {
        title: "Warm".into(),
        artist_id: ArtistId::new(99),
        ..TrackFields::default()
    };
    let pdb = pdb_bytes(vec![track_row(1, fields)]);
    // Category 1, tag 2 in it; track 1 tagged 2 and 7 (no tag), track 5 (no track) 2.
    let rows = vec![
        ExtRow::Tag(TagRow::new_category(TagId::new(1).unwrap(), "Genre", 0)),
        ExtRow::Tag(TagRow::new_tag(
            TagId::new(2).unwrap(),
            TagId::new(1).unwrap(),
            "Techno",
            0,
        )),
        ExtRow::Link(TrackTagRow::new(id(1), TagId::new(2).unwrap())),
        ExtRow::Link(TrackTagRow::new(id(1), TagId::new(7).unwrap())),
        ExtRow::Link(TrackTagRow::new(id(5), TagId::new(2).unwrap())),
    ];
    let ext = write_file::<ExtSchema>(4096, rows)
        .unwrap()
        .to_bytes()
        .unwrap();
    let source = BTreeMap::from([(export_pdb_path(), pdb), (export_ext_pdb_path(), ext)]);
    let stick = Stick::open(source).unwrap();
    let issues = stick.issues();
    assert_eq!(issues.len(), 3, "{issues:?}");
    let warm = track_name(1, Some("Warm"), None);
    assert!(
        matches!(
            &issues[0],
            Issue::MissingTrackDetail { track, detail: TrackDetail::Artist(artist) }
                if *track == warm && artist.get() == 99
        ),
        "{issues:?}"
    );
    assert!(
        matches!(
            &issues[1],
            Issue::MissingMyTag { track, tag, track_missing: false }
                if *track == warm && tag.get() == 7
        ),
        "{issues:?}"
    );
    assert!(
        matches!(
            &issues[2],
            Issue::TaggedTrackMissing { track, tags } if *track == id(5) && tags == &["Techno"]
        ),
        "{issues:?}"
    );
    // The raw references stay reachable.
    assert_eq!(stick.database().dangling_references().count(), 1);
    assert_eq!(stick.ext_database().dangling_references().count(), 1);
}

/// Folder `Sets` (1) at the root, holding playlist `Warm` (2), and `more` rows.
fn sets_warm(more: Vec<ExportRow>) -> Stick<BTreeMap<StickPath, Vec<u8>>> {
    use crate::pdb::PlaylistNode as NodeRow;
    let mut rows = vec![
        ExportRow::PlaylistNode(NodeRow::new(list(1), None, 0, true, "Sets")),
        ExportRow::PlaylistNode(NodeRow::new(list(2), Some(list(1)), 0, false, "Warm")),
    ];
    rows.extend(more);
    rows_stick(rows)
}

#[test]
fn a_missing_track_in_a_playlist_names_its_path() {
    use crate::pdb::PlaylistEntry;
    let stick = sets_warm(vec![
        track_row(1, TrackFields::default()),
        ExportRow::PlaylistEntry(PlaylistEntry::new(1, id(1), list(2))),
        ExportRow::PlaylistEntry(PlaylistEntry::new(2, id(9), list(2))),
    ]);
    let warm = PlaylistName {
        id: list(2),
        path: vec!["Sets".into(), "Warm".into()],
        kind: NodeKind::Playlist,
    };
    assert!(
        matches!(
            stick.issues(),
            [Issue::MissingPlaylistTrack { playlist, position: 2, track: Some(track) }]
                if *playlist == warm && *track == id(9)
        ),
        "{:?}",
        stick.issues()
    );
}

/// An entry row of `(entry index, track, playlist)`, zeros included.
fn raw_entry_row(values: [u32; 3]) -> ExportRow {
    use crate::pdb::PlaylistEntry;
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    let row = PlaylistEntry::decode(&crate::pdb::RawRow::new(0, &bytes, 0)).unwrap();
    ExportRow::PlaylistEntry(row)
}

/// Entries of a missing playlist, or of playlist 0, are one issue per playlist listing
/// their tracks, not an issue per entry.
#[test]
fn entries_of_a_missing_playlist_are_one_issue() {
    let stick = sets_warm(vec![
        track_row(1, TrackFields::default()),
        // Playlist 7 is missing: track 1, track 0, missing track 9.
        raw_entry_row([1, 1, 7]),
        raw_entry_row([2, 0, 7]),
        raw_entry_row([3, 9, 7]),
        // Playlist 0: track 1.
        raw_entry_row([1, 1, 0]),
    ]);
    let issues = stick.issues();
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert!(
        matches!(
            &issues[0],
            Issue::EntriesOfMissingPlaylist { playlist: None, tracks } if *tracks == [id(1)]
        ),
        "{issues:?}"
    );
    assert!(
        matches!(
            &issues[1],
            Issue::EntriesOfMissingPlaylist { playlist: Some(p), tracks }
                if *p == list(7) && *tracks == [id(1), id(9)]
        ),
        "{issues:?}"
    );
}

#[test]
fn an_entry_of_track_0_is_a_missing_playlist_track_without_a_track() {
    let stick = sets_warm(vec![raw_entry_row([1, 0, 2])]);
    assert!(
        matches!(
            stick.issues(),
            [Issue::MissingPlaylistTrack { playlist, position: 1, track: None }]
                if playlist.path == ["Sets", "Warm"]
        ),
        "{:?}",
        stick.issues()
    );
}

/// One issue of every kind, in `Issue`'s order. `exportExt.pdb` that can't be read has no
/// My Tag issues on a real stick, so this calls `issues::find` with an unreadable error and
/// a readable ext database.
#[test]
fn issues_come_in_the_documented_order() {
    use crate::pdb::{Album as AlbumRow, AlbumId};
    let fields = TrackFields {
        title: "Warm".into(),
        artist_id: ArtistId::new(99),
        file_path: "relative.aiff".into(),
        ..TrackFields::default()
    };
    let rows = vec![
        track_row(1, fields),
        ExportRow::Album(AlbumRow::new(
            AlbumId::new(3).unwrap(),
            "Isles",
            ArtistId::new(99),
        )),
        node_row(5, 99, 0, true),
        node_row(2, 0, 0, false),
        raw_entry_row([1, 9, 2]),
        raw_entry_row([1, 1, 7]),
    ];
    let db = Database::from_pdb(&Pdb::from_bytes(&pdb_bytes(rows)).unwrap()).unwrap();
    let tag = |raw| TagId::new(raw).unwrap();
    let ext_rows = vec![
        // Tag 2 in missing category 5.
        ExtRow::Tag(TagRow::new_tag(tag(2), tag(5), "Techno", 0)),
        // Track 1 linked to missing tag 8; missing track 6 to tag 2.
        ExtRow::Link(TrackTagRow::new(id(1), tag(8))),
        ExtRow::Link(TrackTagRow::new(id(6), tag(2))),
    ];
    let ext_bytes = write_file::<ExtSchema>(4096, ext_rows)
        .unwrap()
        .to_bytes()
        .unwrap();
    let ext = ExtDatabase::from_pdb(&Pdb::from_bytes(&ext_bytes).unwrap()).unwrap();
    let unreadable = ReadError::new("/PIONEER/rekordbox/exportExt.pdb", ReadErrorKind::Missing);
    let tree = playlists::Tree::new(&db);
    let issues = issues::find(&db, &ext, Some(unreadable), &tree);
    let kinds: Vec<&str> = issues
        .iter()
        .map(|issue| match issue {
            Issue::MissingTrackDetail { .. } => "track detail",
            Issue::MissingAlbumArtist { .. } => "album artist",
            Issue::PlaylistMoved { .. } => "moved",
            Issue::MissingPlaylistTrack { .. } => "playlist track",
            Issue::EntriesOfMissingPlaylist { .. } => "missing playlist",
            Issue::BadAudioPath { .. } => "audio path",
            Issue::Unreadable(_) => "unreadable",
            Issue::MissingMyTagCategory { .. } => "tag category",
            Issue::MissingMyTag { .. } => "my tag",
            Issue::TaggedTrackMissing { .. } => "tagged track",
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "track detail",
            "album artist",
            "moved",
            "playlist track",
            "missing playlist",
            "audio path",
            "unreadable",
            "tag category",
            "my tag",
            "tagged track",
        ]
    );
}

#[test]
fn a_missing_album_artist_names_the_album() {
    use crate::pdb::{Album as AlbumRow, AlbumId};
    let album = |raw, name| {
        let artist = ArtistId::new(99);
        ExportRow::Album(AlbumRow::new(AlbumId::new(raw).unwrap(), name, artist))
    };
    let stick = rows_stick(vec![album(3, "Isles"), album(4, "")]);
    let issues = stick.issues();
    assert_eq!(issues.len(), 2, "{issues:?}");
    let expected = [(3, Some("Isles")), (4, None)];
    for (issue, (raw, name)) in issues.iter().zip(expected) {
        assert!(
            matches!(
                issue,
                Issue::MissingAlbumArtist { album, name: n, artist }
                    if album.get() == raw && n.as_deref() == name && artist.get() == 99
            ),
            "{issues:?}"
        );
    }
}

#[test]
fn a_tag_in_a_missing_category_names_the_tag() {
    let tag = |raw| TagId::new(raw).unwrap();
    let rows = vec![ExtRow::Tag(TagRow::new_tag(tag(2), tag(5), "Techno", 0))];
    let ext = write_file::<ExtSchema>(4096, rows)
        .unwrap()
        .to_bytes()
        .unwrap();
    let source = BTreeMap::from([
        (export_pdb_path(), pdb_bytes(vec![])),
        (export_ext_pdb_path(), ext),
    ]);
    let stick = Stick::open(source).unwrap();
    assert!(
        matches!(
            stick.issues(),
            [Issue::MissingMyTagCategory { tag, name, category }]
                if *tag == TagId::new(2).unwrap() && name == "Techno" && category.get() == 5
        ),
        "{:?}",
        stick.issues()
    );
}

/// A link of a track `export.pdb` doesn't have to a tag the stick doesn't have: the issue
/// says so instead of naming an untitled track.
#[test]
fn a_missing_my_tag_of_a_missing_track_says_both_are_missing() {
    let rows = vec![ExtRow::Link(TrackTagRow::new(
        id(5),
        TagId::new(7).unwrap(),
    ))];
    let ext = write_file::<ExtSchema>(4096, rows)
        .unwrap()
        .to_bytes()
        .unwrap();
    let source = BTreeMap::from([
        (export_pdb_path(), pdb_bytes(vec![])),
        (export_ext_pdb_path(), ext),
    ]);
    let stick = Stick::open(source).unwrap();
    let texts: Vec<String> = stick.issues().iter().map(ToString::to_string).collect();
    assert_eq!(
        texts,
        [
            "a track the stick doesn't have has a My Tag the stick doesn't have",
            "a track the stick doesn't have has My Tags",
        ]
    );
}

#[test]
fn track_names_display_with_fallbacks() {
    let cases = [
        (
            track_name(1, Some("Warm"), Some("Bicep")),
            "track 'Warm' by Bicep",
        ),
        (track_name(1, Some("Warm"), None), "track 'Warm'"),
        (track_name(1, None, None), "an untitled track"),
        (
            track_name(1, None, Some("Bicep")),
            "an untitled track by Bicep",
        ),
    ];
    for (name, expected) in cases {
        assert_eq!(name.to_string(), expected);
    }
}

#[test]
fn issues_display_in_music_terms() {
    use crate::pdb::{AlbumId, ArtworkId, GenreId};
    use NodeKind::{Folder, Playlist};
    let warm = || track_name(1, Some("Warm"), Some("Bicep"));
    let detail = |detail| Issue::MissingTrackDetail {
        track: warm(),
        detail,
    };
    let album = |name: Option<&str>| Issue::MissingAlbumArtist {
        album: AlbumId::new(3).unwrap(),
        name: name.map(str::to_owned),
        artist: ArtistId::new(99).unwrap(),
    };
    let moved = |playlist, reason| Issue::PlaylistMoved { playlist, reason };
    let entries = |tracks: &[u32]| Issue::EntriesOfMissingPlaylist {
        playlist: Some(list(7)),
        tracks: tracks.iter().map(|&raw| id(raw)).collect(),
    };
    let tagged = |tags: &[&str]| Issue::TaggedTrackMissing {
        track: id(5),
        tags: tags.iter().map(|&t| t.to_owned()).collect(),
    };
    let unreadable = ReadError::new("/PIONEER/rekordbox/exportExt.pdb", ReadErrorKind::Missing);
    let cases = [
        (
            detail(TrackDetail::Artist(ArtistId::new(9).unwrap())),
            "track 'Warm' by Bicep names an artist the stick doesn't have",
        ),
        (
            detail(TrackDetail::Genre(GenreId::new(9).unwrap())),
            "track 'Warm' by Bicep names a genre the stick doesn't have",
        ),
        (
            detail(TrackDetail::Artwork(ArtworkId::new(9).unwrap())),
            "track 'Warm' by Bicep names artwork the stick doesn't have",
        ),
        (
            album(Some("Isles")),
            "album 'Isles' names an artist the stick doesn't have",
        ),
        (
            album(None),
            "an untitled album names an artist the stick doesn't have",
        ),
        (
            moved(
                named(4, &["Warm"], Playlist),
                Misplacement::MissingFolder(list(99)),
            ),
            "playlist 'Warm' is in a folder the stick doesn't have, so it is shown at the top \
             level",
        ),
        (
            moved(
                named(4, &["Sub"], Playlist),
                Misplacement::InPlaylist(named(3, &["Sets", "Warm"], Playlist)),
            ),
            "playlist 'Sub' is inside playlist 'Sets/Warm', so it is shown at the top level",
        ),
        (
            moved(named(1, &["A"], Folder), Misplacement::FolderLoop),
            "folder 'A' is in a loop of folders, so it is shown at the top level",
        ),
        (
            Issue::MissingPlaylistTrack {
                playlist: named(2, &["Sets", "Warm"], Playlist),
                position: 3,
                track: Some(id(9)),
            },
            "playlist 'Sets/Warm' lists a track the stick doesn't have at position 3",
        ),
        (
            entries(&[1, 9]),
            "a playlist the stick doesn't have lists 2 tracks",
        ),
        (
            entries(&[1]),
            "a playlist the stick doesn't have lists 1 track",
        ),
        (
            Issue::MissingMyTagCategory {
                tag: TagId::new(2).unwrap(),
                name: "Techno".into(),
                category: TagId::new(5).unwrap(),
            },
            "My Tag 'Techno' is in a category the stick doesn't have, so no track shows it",
        ),
        (
            Issue::MissingMyTag {
                track: warm(),
                tag: TagId::new(7).unwrap(),
                track_missing: false,
            },
            "track 'Warm' by Bicep has a My Tag the stick doesn't have",
        ),
        (
            Issue::MissingMyTag {
                track: track_name(5, None, None),
                tag: TagId::new(7).unwrap(),
                track_missing: true,
            },
            "a track the stick doesn't have has a My Tag the stick doesn't have",
        ),
        (
            tagged(&["Techno", "Warm"]),
            "a track the stick doesn't have is tagged 'Techno', 'Warm'",
        ),
        (tagged(&[]), "a track the stick doesn't have has My Tags"),
        (
            Issue::Unreadable(unreadable),
            "the stick's My Tags could not be read: /PIONEER/rekordbox/exportExt.pdb: missing",
        ),
        (
            Issue::BadAudioPath {
                track: warm(),
                error: crate::layout::PathError::NotAbsolute,
            },
            "track 'Warm' by Bicep has an audio file path the stick can't use: path is not \
             absolute",
        ),
    ];
    for (issue, expected) in cases {
        assert_eq!(issue.to_string(), expected);
    }
}

/// Every misplaced node is one issue, by id, named by its path in `playlists()`; nothing
/// else about the tree is an issue.
#[test]
fn misplaced_playlists_are_issues_with_their_paths() {
    let rows = vec![
        // Folders 1 and 2 are each other's parent.
        node_row(1, 2, 0, true),
        node_row(2, 1, 0, true),
        // Playlist 4 is in playlist 3, at the root.
        node_row(3, 0, 0, false),
        node_row(4, 3, 0, false),
        // Folder 5's parent is missing; playlist 6 is in 5, and playlist 10 in 6.
        node_row(5, 99, 0, true),
        node_row(6, 5, 0, false),
        node_row(10, 6, 0, false),
        // Reachable: folder 7 at the root, playlist 8 in it.
        node_row(7, 0, 0, true),
        node_row(8, 7, 0, false),
    ];
    let stick = rows_stick(rows);
    let moved = moved(&stick);
    assert_eq!(moved.len(), stick.issues().len(), "{:?}", stick.issues());
    use NodeKind::{Folder, Playlist};
    assert_eq!(
        moved,
        [
            (named(1, &["Name1"], Folder), Misplacement::FolderLoop),
            (
                named(4, &["Name4"], Playlist),
                Misplacement::InPlaylist(named(3, &["Name3"], Playlist))
            ),
            (
                named(5, &["Name5"], Folder),
                Misplacement::MissingFolder(list(99))
            ),
            (
                named(10, &["Name10"], Playlist),
                Misplacement::InPlaylist(named(6, &["Name5", "Name6"], Playlist))
            ),
        ]
    );
    let top: Vec<u32> = stick.playlists().iter().map(|p| p.id.get()).collect();
    assert_eq!(top, [3, 7, 1, 4, 5, 10]);
}

#[test]
fn audio_paths_that_are_no_stick_paths_are_issues() {
    let path = |file_path: &str| TrackFields {
        file_path: file_path.into(),
        ..TrackFields::default()
    };
    let rows = vec![
        track_row(1, path("Contents/relative.aiff")),
        track_row(2, path("")),
        track_row(3, path("/Contents/a/b/c.aiff")),
    ];
    let stick = Stick::open(BTreeMap::from([(export_pdb_path(), pdb_bytes(rows))])).unwrap();
    let [Issue::BadAudioPath { track, error }] = stick.issues() else {
        panic!("one bad audio path: {:?}", stick.issues());
    };
    assert_eq!(
        (track, error),
        (
            &track_name(1, None, None),
            &crate::layout::PathError::NotAbsolute
        )
    );
}

// --- Stage 3: TrackInfo ----------------------------------------------------------------

/// `new` built into a one-track export and read back.
fn read_back(new: NewTrack) -> TrackInfo {
    let mut builder = ExportBuilder::new(date());
    let id = builder.add_track(new).unwrap();
    let stick = Stick::open(builder.build().unwrap()).unwrap();
    assert!(stick.issues().is_empty(), "{:?}", stick.issues());
    stick.track(id).expect("the track")
}

fn text(s: &str) -> Option<String> {
    Some(s.to_owned())
}

#[test]
fn names_read_back_as_given() {
    let info = read_back(NewTrack {
        title: "Jóga".into(),
        album_artist: "Various".into(),
        original_artist: "Orig".into(),
        remixer: "Remixer".into(),
        composer: "Composer".into(),
        lyricist: "Lyricist".into(),
        label: "Label".into(),
        mix_name: "Extended Mix".into(),
        ..track("Björk", "Homogenic", "01.aiff")
    });
    let names = [
        &info.title,
        &info.artist,
        &info.album,
        &info.album_artist,
        &info.original_artist,
        &info.remixer,
        &info.composer,
        &info.lyricist,
        &info.label,
        &info.mix_name,
    ];
    let expected = [
        "Jóga",
        "Björk",
        "Homogenic",
        "Various",
        "Orig",
        "Remixer",
        "Composer",
        "Lyricist",
        "Label",
        "Extended Mix",
    ];
    assert_eq!(names, expected.map(text).each_ref());
}

#[test]
fn empty_names_are_none() {
    let info = read_back(NewTrack {
        title: String::new(),
        ..track("", "", "01.aiff")
    });
    let names = [
        &info.title,
        &info.artist,
        &info.album,
        &info.album_artist,
        &info.original_artist,
        &info.remixer,
        &info.composer,
        &info.lyricist,
        &info.label,
        &info.mix_name,
        &info.genre,
        &info.key,
    ];
    assert_eq!(names, [&None; 12]);
    assert_eq!(info.color, None);
    assert_eq!(info.my_tags, []);
}

#[test]
fn classification_reads_back_with_tags_in_rekordboxs_order() {
    let info = read_back(NewTrack {
        genre: "Techno".into(),
        key: "8A".into(),
        color: ColorId::new(3),
        rating: 4,
        my_tags: vec![
            tag("Mood", "Dark"),
            tag("Genre", "Techno"),
            tag("Mood", "Warm"),
        ],
        ..track("A", "B", "1.aiff")
    });
    assert_eq!((info.genre, info.key), (text("Techno"), text("8A")));
    let color = info.color.expect("a colour");
    assert_eq!(
        (color.label, color.name.as_str()),
        (ColorLabel::Orange, "Orange")
    );
    assert_eq!(info.rating, 4);
    // By category position (Mood first, as first seen), then tag position.
    assert_eq!(
        info.my_tags,
        [
            tag("Mood", "Dark"),
            tag("Mood", "Warm"),
            tag("Genre", "Techno")
        ]
    );
}

#[test]
fn colour_labels_are_rekordboxs_eight_by_id() {
    let labels = [
        ColorLabel::Pink,
        ColorLabel::Red,
        ColorLabel::Orange,
        ColorLabel::Yellow,
        ColorLabel::Green,
        ColorLabel::Aqua,
        ColorLabel::Blue,
        ColorLabel::Purple,
    ];
    for (raw, label) in (1..).zip(labels) {
        assert_eq!(ColorLabel::from_id(ColorId::new(raw).unwrap()), label);
    }
    let other = ColorId::new(9).unwrap();
    assert_eq!(ColorLabel::from_id(other), ColorLabel::Other(9));
}

#[test]
fn a_colour_labels_id_inverts_from_id() {
    for raw in [1, 2, 3, 4, 5, 6, 7, 8, 9, 42, u16::MAX] {
        let label = ColorLabel::from_id(ColorId::new(raw).unwrap());
        assert_eq!(label.id(), raw, "{label:?}");
    }
    assert_eq!(ColorLabel::Purple.id(), 8);
}

#[test]
fn dates_and_numbers_read_back() {
    let added = ExportDate::new(2020, 2, 29).unwrap();
    let analysed = ExportDate::new(2021, 3, 1).unwrap();
    let info = read_back(NewTrack {
        year: 1997,
        release_date: "1997-09-22".into(),
        date_added: Some(added),
        analysis_date: Some(analysed),
        track_number: 7,
        disc_number: 2,
        play_count: 12,
        tempo: Some(Bpm::from_centi(12_850)),
        ..track("A", "B", "1.aiff")
    });
    assert_eq!(info.year, Some(1997));
    assert_eq!(info.release_date, text("1997-09-22"));
    assert_eq!(
        (info.date_added, info.analysis_date),
        (
            Some(StickDate::Date(added)),
            Some(StickDate::Date(analysed))
        )
    );
    assert_eq!((info.track_number, info.disc_number), (Some(7), Some(2)));
    assert_eq!(info.play_count, 12);
    assert_eq!(info.tempo, Some(Bpm::from_centi(12_850)));
    // 8,908,156 frames at 44.1 kHz: 201.999 s.
    assert_eq!(info.duration_secs, 201);
    // An empty date is no date.
    let fields = TrackFields {
        date_added: String::new(),
        analysis_date: String::new(),
        ..TrackFields::default()
    };
    let pdb = pdb_bytes(vec![track_row(1, fields)]);
    let stick = Stick::open(BTreeMap::from([(export_pdb_path(), pdb)])).unwrap();
    let info = stick.track(id(1)).unwrap();
    assert_eq!((info.date_added, info.analysis_date), (None, None));
    assert_eq!(StickDate::parse(""), None);
}

#[test]
fn stick_dates_display_as_stored() {
    let date = StickDate::parse("2026-12-14").unwrap();
    assert_eq!(
        date,
        StickDate::Date(ExportDate::new(2026, 12, 14).unwrap())
    );
    assert_eq!(date.to_string(), "2026-12-14");
    assert_eq!(date.date(), ExportDate::new(2026, 12, 14));
    let text = StickDate::parse("14/12/2026").unwrap();
    assert_eq!(text.to_string(), "14/12/2026");
    assert_eq!(text.date(), None);
}

#[test]
fn zero_numbers_are_none_and_dates_default_to_the_builders() {
    let info = read_back(track("A", "B", "1.aiff"));
    assert_eq!(info.year, None);
    assert_eq!(info.release_date, None);
    assert_eq!(
        (info.date_added, info.analysis_date),
        (Some(StickDate::Date(date())), Some(StickDate::Date(date())))
    );
    assert_eq!((info.track_number, info.disc_number), (None, None));
    assert_eq!((info.play_count, info.rating), (0, 0));
    assert_eq!(info.tempo, None);
}

#[test]
fn free_text_and_isrc_read_back_and_empty_is_none() {
    let info = read_back(NewTrack {
        comment: "a comment".into(),
        message: "a message".into(),
        isrc: "GBAYE9700123".into(),
        ..track("A", "B", "1.aiff")
    });
    assert_eq!(
        (info.comment, info.message, info.isrc),
        (text("a comment"), text("a message"), text("GBAYE9700123"))
    );
    let info = read_back(track("A", "B", "1.aiff"));
    assert_eq!((info.comment, info.message, info.isrc), (None, None, None));
}

#[test]
fn the_audio_file_reads_back_with_its_path_and_size() {
    let mut builder = ExportBuilder::new(date());
    let new = NewTrack {
        format: AudioFormat::Wav,
        file_size: 98_765_432,
        sample_rate: 48_000,
        sample_depth: 24,
        bitrate: 2_304,
        frames: 48_000 * 60,
        ..track("Björk", "Homogenic", "01 Jóga.wav")
    };
    let id = builder.add_track(new).unwrap();
    let export = builder.build().unwrap();
    let (_, destination) = export.audio_destinations().next().unwrap();
    let destination = destination.as_stick_path().clone();
    let stick = Stick::open(&export).unwrap();
    let audio = stick.track(id).unwrap().audio;
    assert_eq!(audio.path, Some(destination));
    assert_eq!(audio.format, FileType::Wav);
    assert_eq!(audio.file_size, 98_765_432);
    assert_eq!(
        (audio.sample_rate, audio.bitrate, audio.sample_depth),
        (48_000, 2_304, 24)
    );
    let aiff = read_back(track("A", "B", "1.aiff")).audio;
    assert_eq!(aiff.format, FileType::Aiff);
}

#[test]
fn tracks_lists_every_track_in_id_order() {
    let mut builder = ExportBuilder::new(date());
    let ids: Vec<TrackId> = ["1.aiff", "2.aiff", "3.aiff"]
        .into_iter()
        .map(|name| builder.add_track(track("A", "B", name)).unwrap())
        .collect();
    let stick = Stick::open(builder.build().unwrap()).unwrap();
    let tracks = stick.tracks();
    assert_eq!(tracks.len(), 3);
    let read: Vec<TrackId> = tracks.map(|t| t.id).collect();
    assert_eq!(read, ids);
    assert_eq!(stick.track(ids[1]).unwrap().id, ids[1]);
    assert_eq!(stick.track(id(99)), None);
}

// --- Stage 4: playlists ----------------------------------------------------------------

fn folder(id: PlaylistId, name: &str, children: Vec<PlaylistNode>) -> PlaylistNode {
    PlaylistNode::folder(id, name, children)
}

fn playlist(id: PlaylistId, name: &str, tracks: &[TrackId]) -> PlaylistNode {
    PlaylistNode::playlist(id, name, tracks.to_vec())
}

fn list(raw: u32) -> PlaylistId {
    PlaylistId::new(raw).unwrap()
}

#[test]
fn playlists_are_a_tree_of_folders_and_playlists() {
    let mut b = ExportBuilder::new(date());
    let t1 = b.add_track(track("A", "B", "1.aiff")).unwrap();
    let t2 = b.add_track(track("A", "B", "2.aiff")).unwrap();
    let sets = b.add_folder("Sets", None).unwrap();
    let friday = b.add_playlist("Friday", None).unwrap();
    let year = b.add_folder("2026", Some(sets)).unwrap();
    let warm = b.add_playlist("Warm", Some(sets)).unwrap();
    let peak = b.add_playlist("Peak", Some(year)).unwrap();
    for (list, track) in [(friday, t2), (friday, t1), (peak, t1)] {
        b.add_to_playlist(list, track).unwrap();
    }
    let stick = Stick::open(b.build().unwrap()).unwrap();
    let tree = stick.playlists();
    assert_eq!(
        tree,
        [
            folder(
                sets,
                "Sets",
                vec![
                    folder(year, "2026", vec![playlist(peak, "Peak", &[t1])]),
                    playlist(warm, "Warm", &[])
                ]
            ),
            playlist(friday, "Friday", &[t2, t1]),
        ]
    );
    let PlaylistKind::Folder(children) = &tree[0].kind else {
        panic!("a folder");
    };
    assert_eq!((children[1].id, children[1].name.as_str()), (warm, "Warm"));
}

/// Playlists of one name are told apart by id.
#[test]
fn playlists_of_one_name_have_their_own_ids() {
    let mut b = ExportBuilder::new(date());
    let first = b.add_playlist("Same", None).unwrap();
    let second = b.add_playlist("Same", None).unwrap();
    let stick = Stick::open(b.build().unwrap()).unwrap();
    let ids: Vec<PlaylistId> = stick.playlists().iter().map(|p| p.id).collect();
    assert_eq!(ids, [first, second]);
}

/// The sort order, not the id, orders siblings, and the entry index orders entries.
#[test]
fn siblings_follow_the_sort_order_and_tracks_the_entry_order() {
    use crate::pdb::{PlaylistEntry, PlaylistNode as NodeRow};
    let rows = vec![
        track_row(1, TrackFields::default()),
        track_row(2, TrackFields::default()),
        ExportRow::PlaylistNode(NodeRow::new(list(1), None, 2, false, "Last")),
        ExportRow::PlaylistNode(NodeRow::new(list(2), None, 0, false, "First")),
        ExportRow::PlaylistNode(NodeRow::new(list(3), None, 1, true, "Middle")),
        ExportRow::PlaylistEntry(PlaylistEntry::new(2, id(1), list(2))),
        ExportRow::PlaylistEntry(PlaylistEntry::new(1, id(2), list(2))),
    ];
    let source = BTreeMap::from([(export_pdb_path(), pdb_bytes(rows))]);
    let stick = Stick::open(source).unwrap();
    assert_eq!(
        stick.playlists(),
        [
            playlist(list(2), "First", &[id(2), id(1)]),
            folder(list(3), "Middle", vec![]),
            playlist(list(1), "Last", &[]),
        ]
    );
}

// --- Nothing dropped: misplaced playlists (ADR-024 amendment) ---------------------------

/// A playlist tree row of `id` named `Name{id}`, in `parent` (0 for the root).
fn node_row(id: u32, parent: u32, sort_order: u32, is_folder: bool) -> ExportRow {
    use crate::pdb::PlaylistNode as NodeRow;
    let name = format!("Name{id}");
    let parent = PlaylistId::new(parent);
    ExportRow::PlaylistNode(NodeRow::new(list(id), parent, sort_order, is_folder, &name))
}

/// A stick of `rows` alone.
fn rows_stick(rows: Vec<ExportRow>) -> Stick<BTreeMap<StickPath, Vec<u8>>> {
    Stick::open(BTreeMap::from([(export_pdb_path(), pdb_bytes(rows))])).unwrap()
}

/// The [`Issue::PlaylistMoved`] issues of `stick`, in order.
fn moved<S: StickSource>(stick: &Stick<S>) -> Vec<(PlaylistName, Misplacement)> {
    stick
        .issues()
        .iter()
        .filter_map(|issue| match issue {
            Issue::PlaylistMoved { playlist, reason } => Some((playlist.clone(), reason.clone())),
            _ => None,
        })
        .collect()
}

/// The name of node `id`, at `path`, of `kind`.
fn named(id: u32, path: &[&str], kind: NodeKind) -> PlaylistName {
    PlaylistName {
        id: list(id),
        path: path.iter().map(|&s| s.to_owned()).collect(),
        kind,
    }
}

#[test]
fn a_folder_in_a_missing_folder_is_shown_after_the_roots_own_nodes() {
    let stick = rows_stick(vec![
        node_row(5, 99, 0, true),
        node_row(6, 5, 0, false),
        node_row(7, 0, 5, true),
        node_row(8, 7, 0, false),
    ]);
    assert_eq!(
        stick.playlists(),
        [
            folder(list(7), "Name7", vec![playlist(list(8), "Name8", &[])]),
            folder(list(5), "Name5", vec![playlist(list(6), "Name6", &[])]),
        ]
    );
    assert_eq!(
        moved(&stick),
        [(
            named(5, &["Name5"], NodeKind::Folder),
            Misplacement::MissingFolder(list(99))
        )]
    );
}

#[test]
fn a_playlist_inside_a_playlist_is_shown_at_the_root() {
    let stick = rows_stick(vec![node_row(3, 0, 0, false), node_row(4, 3, 0, false)]);
    assert_eq!(
        stick.playlists(),
        [
            playlist(list(3), "Name3", &[]),
            playlist(list(4), "Name4", &[]),
        ]
    );
    assert_eq!(
        moved(&stick),
        [(
            named(4, &["Name4"], NodeKind::Playlist),
            Misplacement::InPlaylist(named(3, &["Name3"], NodeKind::Playlist))
        )]
    );
}

#[test]
fn a_loop_of_folders_is_shown_from_its_lowest_id() {
    let stick = rows_stick(vec![
        node_row(1, 2, 0, true),
        node_row(2, 1, 0, true),
        node_row(9, 2, 0, false),
    ]);
    assert_eq!(
        stick.playlists(),
        [folder(
            list(1),
            "Name1",
            vec![folder(
                list(2),
                "Name2",
                vec![playlist(list(9), "Name9", &[])]
            )]
        )]
    );
    assert_eq!(
        moved(&stick),
        [(
            named(1, &["Name1"], NodeKind::Folder),
            Misplacement::FolderLoop
        )]
    );
}

#[test]
fn a_folder_that_is_its_own_parent_is_shown_once_at_the_top_level() {
    let stick = rows_stick(vec![node_row(1, 1, 0, true)]);
    assert_eq!(stick.playlists(), [folder(list(1), "Name1", vec![])]);
    assert_eq!(
        moved(&stick),
        [(
            named(1, &["Name1"], NodeKind::Folder),
            Misplacement::FolderLoop
        )]
    );
}

#[test]
fn a_folder_under_a_loop_stays_under_its_parent() {
    let stick = rows_stick(vec![
        node_row(1, 2, 0, true),
        node_row(2, 1, 0, true),
        node_row(5, 1, 0, true),
    ]);
    assert_eq!(
        stick.playlists(),
        [folder(
            list(1),
            "Name1",
            vec![
                folder(list(2), "Name2", vec![]),
                folder(list(5), "Name5", vec![])
            ]
        )]
    );
    assert_eq!(
        moved(&stick),
        [(
            named(1, &["Name1"], NodeKind::Folder),
            Misplacement::FolderLoop
        )]
    );
}

/// Folder 1 is in playlist 2, which is in folder 1: only 1 is lifted, as it is in a
/// playlist; 2 is not the lowest id of the loop, so it stays in 1.
#[test]
fn a_loop_through_a_playlist_lifts_the_node_in_the_playlist() {
    let stick = rows_stick(vec![node_row(1, 2, 0, true), node_row(2, 1, 0, false)]);
    assert_eq!(
        stick.playlists(),
        [folder(
            list(1),
            "Name1",
            vec![playlist(list(2), "Name2", &[])]
        )]
    );
    assert_eq!(
        moved(&stick),
        [(
            named(1, &["Name1"], NodeKind::Folder),
            Misplacement::InPlaylist(named(2, &["Name1", "Name2"], NodeKind::Playlist))
        )]
    );
}

/// A playlist that is its own parent is inside a playlist: itself.
#[test]
fn a_playlist_that_is_its_own_parent_is_inside_itself() {
    let stick = rows_stick(vec![node_row(3, 3, 0, false)]);
    assert_eq!(stick.playlists(), [playlist(list(3), "Name3", &[])]);
    assert_eq!(
        moved(&stick),
        [(
            named(3, &["Name3"], NodeKind::Playlist),
            Misplacement::InPlaylist(named(3, &["Name3"], NodeKind::Playlist))
        )]
    );
}

#[test]
fn descendants_of_a_lifted_node_keep_their_paths_below_it() {
    let stick = rows_stick(vec![
        node_row(5, 99, 0, true),
        node_row(6, 5, 0, true),
        node_row(7, 6, 0, true),
        node_row(8, 7, 0, false),
        node_row(9, 8, 0, false),
    ]);
    let deepest = named(8, &["Name5", "Name6", "Name7", "Name8"], NodeKind::Playlist);
    assert_eq!(
        moved(&stick),
        [
            (
                named(5, &["Name5"], NodeKind::Folder),
                Misplacement::MissingFolder(list(99))
            ),
            (
                named(9, &["Name9"], NodeKind::Playlist),
                Misplacement::InPlaylist(deepest)
            ),
        ]
    );
    let top: Vec<u32> = stick.playlists().iter().map(|p| p.id.get()).collect();
    assert_eq!(top, [5, 9]);
}

// --- Stage 5: artwork ------------------------------------------------------------------

/// A made-up JPEG: the SOI marker and a few bytes.
const JPEG: [u8; 6] = [0xff, 0xd8, 0xff, 0xe0, 1, 2];
const PNG: [u8; 9] = [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 7];

/// A stick of one track with artwork `JPEG`, as a map, the track's id and the artwork row's
/// path.
fn artwork_stick() -> (BTreeMap<StickPath, Vec<u8>>, TrackId, StickPath) {
    let mut builder = ExportBuilder::new(date());
    let new = NewTrack {
        artwork: Some(JPEG.to_vec()),
        ..track("A", "B", "1.aiff")
    };
    let id = builder.add_track(new).unwrap();
    let export = builder.build().unwrap();
    let stick = Stick::open(&export).unwrap();
    let db = stick.database();
    let row = db.artwork_of(db.track(id).unwrap()).unwrap();
    let path = StickPath::parse(row.path()).unwrap();
    (files(&export), id, path)
}

#[test]
fn artwork_reads_back_the_standard_image_as_given() {
    let mut builder = ExportBuilder::new(date());
    let new = NewTrack {
        artwork: Some(JPEG.to_vec()),
        ..track("A", "B", "1.aiff")
    };
    let id = builder.add_track(new).unwrap();
    let stick = Stick::open(builder.build().unwrap()).unwrap();
    let artwork = stick.artwork(id).unwrap().expect("artwork");
    assert_eq!(artwork.bytes, JPEG);
    assert_eq!(artwork.format, ImageFormat::Jpeg);
    assert_eq!(artwork.variant, ArtworkVariant::Standard);
}

#[test]
fn the_large_image_comes_first() {
    let (mut files, id, path) = artwork_stick();
    let large = [0xff, 0xd8, 9, 9, 9];
    files.insert(ArtworkPath::large(&path).unwrap(), large.to_vec());
    let stick = Stick::open(files).unwrap();
    let artwork = stick.artwork(id).unwrap().expect("artwork");
    assert_eq!(
        (artwork.bytes.as_slice(), artwork.variant),
        (&large[..], ArtworkVariant::Large)
    );
}

#[test]
fn missing_artwork_files_are_an_error_naming_the_rows_path() {
    let (mut files, id, path) = artwork_stick();
    files.remove(&path);
    let stick = Stick::open(files).unwrap();
    let err = stick.artwork(id).unwrap_err();
    assert!(matches!(err.kind, ReadErrorKind::Missing), "{err:?}");
    assert_eq!(err.path, path.as_str());
}

#[test]
fn no_artwork_a_dangling_artwork_and_no_track_are_none() {
    use crate::pdb::ArtworkId;
    let no_artwork = read_back(track("A", "B", "1.aiff"));
    let mut builder = ExportBuilder::new(date());
    builder.add_track(track("A", "B", "1.aiff")).unwrap();
    let stick = Stick::open(builder.build().unwrap()).unwrap();
    assert!(stick.artwork(no_artwork.id).unwrap().is_none());
    assert!(stick.artwork(id(99)).unwrap().is_none());
    let fields = TrackFields {
        artwork_id: ArtworkId::new(99),
        ..TrackFields::default()
    };
    let pdb = pdb_bytes(vec![track_row(1, fields)]);
    let stick = Stick::open(BTreeMap::from([(export_pdb_path(), pdb)])).unwrap();
    assert!(stick.artwork(id(1)).unwrap().is_none());
    assert!(
        matches!(
            stick.issues(),
            [Issue::MissingTrackDetail {
                detail: TrackDetail::Artwork(_),
                ..
            }]
        ),
        "{:?}",
        stick.issues()
    );
}

#[test]
fn an_artwork_path_that_is_no_stick_path_is_an_error() {
    use crate::pdb::{Artwork as ArtworkRow, ArtworkId};
    let artwork = ArtworkId::new(1).unwrap();
    let fields = TrackFields {
        artwork_id: Some(artwork),
        ..TrackFields::default()
    };
    let rows = vec![
        track_row(1, fields),
        ExportRow::Artwork(ArtworkRow::new(artwork, "PIONEER/a1.jpg")),
    ];
    let stick = Stick::open(BTreeMap::from([(export_pdb_path(), pdb_bytes(rows))])).unwrap();
    let err = stick.artwork(id(1)).unwrap_err();
    assert!(matches!(err.kind, ReadErrorKind::BadPath(_)), "{err:?}");
    assert_eq!(err.path, "PIONEER/a1.jpg");
}

#[test]
fn the_format_is_sniffed_from_the_magic_bytes() {
    let (mut files, id, path) = artwork_stick();
    files.insert(path.clone(), PNG.to_vec());
    let stick = Stick::open(&files).unwrap();
    assert_eq!(stick.artwork(id).unwrap().unwrap().format, ImageFormat::Png);
    files.insert(path, b"GIF89a".to_vec());
    let stick = Stick::open(&files).unwrap();
    assert_eq!(
        stick.artwork(id).unwrap().unwrap().format,
        ImageFormat::Unknown
    );
    assert_eq!(ImageFormat::sniff(&JPEG), ImageFormat::Jpeg);
    assert_eq!(ImageFormat::sniff(&[0xff]), ImageFormat::Unknown);
    assert_eq!(ImageFormat::sniff(&PNG[..7]), ImageFormat::Unknown);
}

// --- Stage 6: analysis -----------------------------------------------------------------

use crate::anlz::{
    AnlzFile, AudioPath, Beat, BeatGrid, CueList, CueSpan, HotCueSlot, TinyWaveformPreview,
    WaveformPreview,
};
use crate::encoding::{BeatInBar, Millis};
use crate::export::Grid;
use crate::layout::{AnlzPath, ContentPath};

fn point(ms: u32) -> CueSpan {
    CueSpan::Point(Millis::new(ms))
}

#[test]
fn analysis_reads_back_the_grid_and_cues_as_given() {
    let tempo = Bpm::from_centi(12_000);
    let beats = vec![
        Beat::new(BeatInBar::One, tempo, Millis::new(500)),
        Beat::new(BeatInBar::Two, tempo, Millis::new(1000)),
        Beat::new(BeatInBar::Three, tempo, Millis::new(1500)),
    ];
    let hot_cues = vec![
        (HotCueSlot::C, point(1000)),
        (
            HotCueSlot::A,
            CueSpan::Loop {
                start: Millis::new(2000),
                end: Millis::new(4000),
            },
        ),
    ];
    let memory_cues = vec![
        point(3000),
        point(500),
        CueSpan::Loop {
            start: Millis::new(6000),
            end: Millis::new(7000),
        },
    ];
    let mut builder = ExportBuilder::new(date());
    let new = NewTrack {
        grid: Grid::Beats(BeatGrid::new(beats.clone())),
        hot_cues: hot_cues.clone(),
        memory_cues: memory_cues.clone(),
        ..track("A", "B", "1.aiff")
    };
    let id = builder.add_track(new).unwrap();
    let stick = Stick::open(builder.build().unwrap()).unwrap();
    let analysis = stick.analysis(id).unwrap().expect("an analysis");
    assert_eq!(analysis.beat_grid, beats);
    let expected_hot: Vec<HotCue> = hot_cues
        .iter()
        .map(|&(slot, span)| HotCue::new(slot, span))
        .collect();
    assert_eq!(analysis.hot_cues, expected_hot);
    let expected_memory: Vec<MemoryCue> = memory_cues.iter().map(|&s| MemoryCue::new(s)).collect();
    assert_eq!(analysis.memory_cues, expected_memory);
    // A track without grid and cues has an empty analysis.
    let mut builder = ExportBuilder::new(date());
    let plain = builder.add_track(track("A", "B", "1.aiff")).unwrap();
    let stick = Stick::open(builder.build().unwrap()).unwrap();
    let analysis = stick.analysis(plain).unwrap().expect("an analysis");
    assert_eq!(
        (analysis.beat_grid, analysis.hot_cues, analysis.memory_cues),
        (vec![], vec![], vec![])
    );
    // The builder's `.EXT` has no `PSSI`.
    assert_eq!(analysis.phrases, None);
}

/// The audio path of the analysis tests' track.
fn content() -> ContentPath {
    ContentPath::for_track("A", "B", "1.aiff")
}

/// A `.DAT` whose `PPTH` is `ppth`, with one hot cue A at `ms`.
fn dat(ppth: &str, ms: u32) -> Vec<u8> {
    AnlzFile::track_dat(
        AudioPath::new(ppth),
        BeatGrid::new(vec![]),
        CueList::hot([(HotCueSlot::A, point(ms))]),
        CueList::memory([]),
        WaveformPreview::flat(2),
        TinyWaveformPreview::flat(1),
    )
    .unwrap()
    .to_bytes()
    .unwrap()
}

/// The `.DAT` path numbered `index` in the track's hashed folder.
fn numbered(index: u16) -> StickPath {
    AnlzPath::for_content(&content(), index).unwrap().dat()
}

/// A path outside the hashed folder, for slot 14.
const ELSEWHERE: &str = "/PIONEER/USBANLZ/P000/00000000/ANLZ0000.DAT";

/// A stick of track 1, the audio file `content()` with `analysis_path` in slot 14, and
/// `files`.
fn analysis_stick(
    analysis_path: &str,
    files: Vec<(StickPath, Vec<u8>)>,
) -> Stick<BTreeMap<StickPath, Vec<u8>>> {
    let fields = TrackFields {
        file_path: content().as_stick_path().as_str().to_owned(),
        analysis_path: analysis_path.to_owned(),
        ..TrackFields::default()
    };
    let mut source: BTreeMap<_, _> = files.into_iter().collect();
    source.insert(export_pdb_path(), pdb_bytes(vec![track_row(1, fields)]));
    Stick::open(source).unwrap()
}

/// The hot cue A of the analysis that was found: which file it came from.
fn found(stick: &Stick<BTreeMap<StickPath, Vec<u8>>>) -> u32 {
    let analysis = stick.analysis(id(1)).unwrap().expect("an analysis");
    let [
        HotCue {
            slot: HotCueSlot::A,
            span: CueSpan::Point(ms),
            ..
        },
    ] = analysis.hot_cues[..]
    else {
        panic!("one hot cue: {:?}", analysis.hot_cues);
    };
    ms.get()
}

#[test]
fn slot_14_comes_first_when_its_ppth_names_the_track() {
    let own = content().as_stick_path().as_str().to_owned();
    let stick = analysis_stick(
        ELSEWHERE,
        vec![
            (StickPath::parse(ELSEWHERE).unwrap(), dat(&own, 14)),
            (numbered(0), dat(&own, 0)),
        ],
    );
    assert_eq!(found(&stick), 14);
}

#[test]
fn otherwise_the_first_numbered_file_whose_ppth_names_the_track() {
    let own = content().as_stick_path().as_str().to_owned();
    let folder = vec![
        (numbered(0), dat("/Contents/Other/x.aiff", 0)),
        (numbered(1), dat(&own, 1)),
        (numbered(2), dat(&own, 2)),
    ];
    // Slot 14 names a missing file.
    let stick = analysis_stick(ELSEWHERE, folder.clone());
    assert_eq!(found(&stick), 1);
    // Slot 14 names another track's file.
    let mut with_other = folder.clone();
    with_other.push((
        StickPath::parse(ELSEWHERE).unwrap(),
        dat("/Contents/Other/y.aiff", 14),
    ));
    assert_eq!(found(&analysis_stick(ELSEWHERE, with_other)), 1);
    // The search stops at the first missing number.
    let gap = vec![
        (numbered(0), dat("/Contents/Other/x.aiff", 0)),
        (numbered(2), dat(&own, 2)),
    ];
    let err = analysis_stick(ELSEWHERE, gap).analysis(id(1)).unwrap_err();
    assert!(matches!(err.kind, ReadErrorKind::Missing), "{err:?}");
}

#[test]
fn a_missing_or_broken_analysis_file_is_an_error_naming_slot_14() {
    let stick = analysis_stick(ELSEWHERE, vec![]);
    let err = stick.analysis(id(1)).unwrap_err();
    assert!(matches!(err.kind, ReadErrorKind::Missing), "{err:?}");
    assert_eq!(err.path, ELSEWHERE);
    let broken = vec![(StickPath::parse(ELSEWHERE).unwrap(), vec![1, 2, 3])];
    let err = analysis_stick(ELSEWHERE, broken)
        .analysis(id(1))
        .unwrap_err();
    assert!(matches!(err.kind, ReadErrorKind::Decode(_)), "{err:?}");
    assert_eq!(err.path, ELSEWHERE);
    let err = analysis_stick("relative/ANLZ0000.DAT", vec![])
        .analysis(id(1))
        .unwrap_err();
    assert!(matches!(err.kind, ReadErrorKind::BadPath(_)), "{err:?}");
    assert_eq!(err.path, "relative/ANLZ0000.DAT");
}

/// `(kind, path)` of track 1's analysis error.
fn analysis_error(analysis_path: &str, files: Vec<(StickPath, Vec<u8>)>) -> (&'static str, String) {
    let err = analysis_stick(analysis_path, files)
        .analysis(id(1))
        .unwrap_err();
    let kind = match err.kind {
        ReadErrorKind::Missing => "missing",
        ReadErrorKind::Decode(_) => "decode",
        ReadErrorKind::BadPath(_) => "bad path",
        ReadErrorKind::OtherTrack => "other track",
        _ => "other",
    };
    (kind, err.path)
}

/// When no file names the track: slot 14's own error first, else the scan's first decode
/// error.
#[test]
fn analysis_errors_put_slot_14_first_then_the_scans_decode_error() {
    let elsewhere = || StickPath::parse(ELSEWHERE).unwrap();
    let broken_0 = || (numbered(0), vec![1, 2, 3]);
    let other = |ms| dat("/Contents/Other/x.aiff", ms);
    let slot = ELSEWHERE.to_owned();
    // Slot 14 is another track's file: OtherTrack, also over a broken numbered file.
    assert_eq!(
        analysis_error(ELSEWHERE, vec![(elsewhere(), other(14))]),
        ("other track", slot.clone())
    );
    assert_eq!(
        analysis_error(ELSEWHERE, vec![(elsewhere(), other(14)), broken_0()]),
        ("other track", slot.clone())
    );
    // Slot 14 is missing: Missing, also over a broken numbered file.
    assert_eq!(
        analysis_error(ELSEWHERE, vec![broken_0()]),
        ("missing", slot.clone())
    );
    // Slot 14 doesn't decode: its Decode, not the numbered file's.
    assert_eq!(
        analysis_error(ELSEWHERE, vec![(elsewhere(), vec![9]), broken_0()]),
        ("decode", slot.clone())
    );
    // Slot 14 is no stick path: BadPath, also over a broken numbered file.
    assert_eq!(
        analysis_error("relative.DAT", vec![broken_0()]),
        ("bad path", "relative.DAT".to_owned())
    );
    // No slot 14: the scan's first decode error.
    assert_eq!(
        analysis_error("", vec![(numbered(0), other(0)), (numbered(1), vec![1])]),
        ("decode", numbered(1).to_string())
    );
}

#[test]
fn a_track_without_analysis_or_no_track_is_none() {
    let stick = analysis_stick("", vec![]);
    assert!(stick.analysis(id(1)).unwrap().is_none());
    assert!(stick.analysis(id(2)).unwrap().is_none());
}

// --- Extended cues and phrases (ADR-025) ------------------------------------------------

use crate::anlz::{CueListKind, ExtendedCue, ExtendedCues, PhraseEntry, SongStructure, Tag};

/// An `.EXT` whose `PPTH` is the analysis tests' track, with `tags` after it.
fn ext(tags: Vec<Tag>) -> Vec<u8> {
    let own = content().as_stick_path().as_str().to_owned();
    let mut all = vec![Tag::Path(AudioPath::new(own))];
    all.extend(tags);
    AnlzFile::new(vec![], all).to_bytes().unwrap()
}

/// The `.EXT` path numbered `index` in the track's hashed folder.
fn numbered_ext(index: u16) -> StickPath {
    AnlzPath::for_content(&content(), index).unwrap().ext()
}

/// Track 1's analysis, from `ANLZ0000.DAT` (hot cue A at 1 ms) and `ext`, if any.
fn analysis_with(ext: Option<Vec<u8>>) -> TrackAnalysis {
    let own = content().as_stick_path().as_str().to_owned();
    let mut files = vec![(numbered(0), dat(&own, 1))];
    files.extend(ext.map(|bytes| (numbered_ext(0), bytes)));
    let stick = analysis_stick("", files);
    stick.analysis(id(1)).unwrap().expect("an analysis")
}

fn looped(start: u32, end: u32) -> CueSpan {
    CueSpan::Loop {
        start: Millis::new(start),
        end: Millis::new(end),
    }
}

#[test]
fn cues_come_from_pco2_with_names_colours_loop_sizes_and_slots_d_to_h() {
    let hot = ExtendedCues::new(
        CueListKind::Hot,
        vec![
            ExtendedCue::hot(HotCueSlot::A, point(100))
                .with_comment("Intro")
                .with_color(0x2a, (0xff, 0x00, 0x17)),
            // All four colour bytes 0: no colour.
            ExtendedCue::hot(HotCueSlot::E, looped(2_000, 4_000))
                .with_loop_size(1, 2)
                .with_color(0, (0, 0, 0)),
            // An empty comment is no name; a palette index without RGB.
            ExtendedCue::hot(HotCueSlot::H, point(300))
                .with_comment("")
                .with_color(5, (0, 0, 0)),
        ],
    );
    let memory = ExtendedCues::new(
        CueListKind::Memory,
        vec![
            ExtendedCue::memory(point(50))
                .with_comment("Drop – Björk")
                .with_color_id(3),
            ExtendedCue::memory(looped(6_000, 7_000)).with_loop_size(4, 1),
            // An unquantized loop has no size.
            ExtendedCue::memory(looped(8_000, 9_000)),
            ExtendedCue::memory(point(70)).without_comment_field(vec![]),
        ],
    );
    let analysis = analysis_with(Some(ext(vec![
        Tag::ExtendedCues(hot),
        Tag::ExtendedCues(memory),
    ])));
    assert_eq!(
        analysis.hot_cues,
        [
            HotCue::new(HotCueSlot::A, point(100))
                .with_name("Intro")
                .with_color(CueColor::new(0x2a, Some((0xff, 0x00, 0x17)))),
            HotCue::new(HotCueSlot::E, looped(2_000, 4_000)).with_loop_size(1, 2),
            HotCue::new(HotCueSlot::H, point(300)).with_color(CueColor::new(5, None)),
        ]
    );
    assert_eq!(
        analysis.memory_cues,
        [
            MemoryCue::new(point(50))
                .with_name("Drop – Björk")
                .with_color(3),
            MemoryCue::new(looped(6_000, 7_000)).with_loop_size(4, 1),
            MemoryCue::new(looped(8_000, 9_000)),
            MemoryCue::new(point(70)),
        ]
    );
    assert_eq!(analysis.phrases, None);
}

/// rekordbox's 0 slot means memory (ADR-025): an entry of the hot list without a slot is
/// kept, after the memory list's own entries.
#[test]
fn a_pco2_hot_cue_without_a_slot_is_a_memory_cue() {
    let hot = ExtendedCues::new(
        CueListKind::Hot,
        vec![
            ExtendedCue::hot(HotCueSlot::A, point(100)),
            ExtendedCue::memory(point(9)).with_comment("X"),
        ],
    );
    let memory = ExtendedCues::new(CueListKind::Memory, vec![ExtendedCue::memory(point(50))]);
    let analysis = analysis_with(Some(ext(vec![
        Tag::ExtendedCues(hot),
        Tag::ExtendedCues(memory),
    ])));
    assert_eq!(analysis.hot_cues, [HotCue::new(HotCueSlot::A, point(100))]);
    assert_eq!(
        analysis.memory_cues,
        [
            MemoryCue::new(point(50)),
            MemoryCue::new(point(9)).with_name("X")
        ]
    );
}

#[test]
fn a_pcob_hot_cue_without_a_slot_is_a_memory_cue() {
    use crate::anlz::Cue;
    let own = content().as_stick_path().as_str().to_owned();
    let dat = AnlzFile::track_dat(
        AudioPath::new(own),
        BeatGrid::new(vec![]),
        CueList::new(
            CueListKind::Hot,
            vec![Cue::hot(HotCueSlot::A, point(100)), Cue::memory(point(9))],
        ),
        CueList::memory([point(50)]),
        WaveformPreview::flat(2),
        TinyWaveformPreview::flat(1),
    )
    .unwrap()
    .to_bytes()
    .unwrap();
    let analysis = analysis_stick("", vec![(numbered(0), dat)])
        .analysis(id(1))
        .unwrap()
        .expect("an analysis");
    assert_eq!(analysis.hot_cues, [HotCue::new(HotCueSlot::A, point(100))]);
    assert_eq!(
        analysis.memory_cues,
        [MemoryCue::new(point(50)), MemoryCue::new(point(9))]
    );
}

#[test]
fn without_pco2_the_cues_come_from_the_dats_pcob() {
    // No `.EXT` at all: no error, and no phrases.
    let analysis = analysis_with(None);
    assert_eq!(analysis.hot_cues, [HotCue::new(HotCueSlot::A, point(1))]);
    assert_eq!(analysis.phrases, None);
    // An `.EXT` without PCO2 or PSSI.
    let analysis = analysis_with(Some(ext(vec![])));
    assert_eq!(analysis.hot_cues, [HotCue::new(HotCueSlot::A, point(1))]);
    assert_eq!(analysis.phrases, None);
    // A PCO2 of memory cues only: the hot cues still come from the PCOB.
    let memory = ExtendedCues::new(
        CueListKind::Memory,
        vec![ExtendedCue::memory(point(9)).with_comment("M")],
    );
    let analysis = analysis_with(Some(ext(vec![Tag::ExtendedCues(memory)])));
    assert_eq!(analysis.hot_cues, [HotCue::new(HotCueSlot::A, point(1))]);
    assert_eq!(
        analysis.memory_cues,
        [MemoryCue::new(point(9)).with_name("M")]
    );
}

#[test]
fn an_ext_that_does_not_decode_is_an_error_naming_it() {
    let own = content().as_stick_path().as_str().to_owned();
    let files = vec![
        (numbered(0), dat(&own, 1)),
        (numbered_ext(0), vec![1, 2, 3]),
    ];
    let err = analysis_stick("", files).analysis(id(1)).unwrap_err();
    assert!(matches!(err.kind, ReadErrorKind::Decode(_)), "{err:?}");
    assert_eq!(err.path, numbered_ext(0).as_str());
}

#[test]
fn an_ext_that_fails_to_read_is_an_io_error_naming_it() {
    /// A stick whose `.EXT` files can't be read.
    #[derive(Debug)]
    struct ExtFails(BTreeMap<StickPath, Vec<u8>>);
    impl StickSource for ExtFails {
        fn read(&self, path: &StickPath) -> io::Result<Option<Vec<u8>>> {
            if path.as_str().ends_with(".EXT") {
                return Err(io::Error::other("bad sector"));
            }
            self.0.read(path)
        }
    }
    let own = content().as_stick_path().as_str().to_owned();
    let fields = TrackFields {
        file_path: own.clone(),
        ..TrackFields::default()
    };
    let source = BTreeMap::from([
        (export_pdb_path(), pdb_bytes(vec![track_row(1, fields)])),
        (numbered(0), dat(&own, 1)),
    ]);
    let stick = Stick::open(ExtFails(source)).unwrap();
    let err = stick.analysis(id(1)).unwrap_err();
    assert!(matches!(err.kind, ReadErrorKind::Io(_)), "{err:?}");
    assert_eq!(err.path, numbered_ext(0).as_str());
}

#[test]
fn the_ext_is_the_sibling_of_slot_14s_dat() {
    let own = content().as_stick_path().as_str().to_owned();
    let sibling = StickPath::parse("/PIONEER/USBANLZ/P000/00000000/ANLZ0000.EXT").unwrap();
    let hot = ExtendedCues::new(
        CueListKind::Hot,
        vec![ExtendedCue::hot(HotCueSlot::B, point(14)).with_comment("Slot 14")],
    );
    let files = vec![
        (StickPath::parse(ELSEWHERE).unwrap(), dat(&own, 1)),
        (sibling, ext(vec![Tag::ExtendedCues(hot)])),
        // The hashed folder's `.EXT` is not the chosen `.DAT`'s sibling.
        (numbered_ext(0), vec![1, 2, 3]),
    ];
    let analysis = analysis_stick(ELSEWHERE, files)
        .analysis(id(1))
        .unwrap()
        .expect("an analysis");
    assert_eq!(
        analysis.hot_cues,
        [HotCue::new(HotCueSlot::B, point(14)).with_name("Slot 14")]
    );
}

/// The phrases of `structure`, read through a stick.
fn phrases_of(structure: SongStructure) -> Phrases {
    let analysis = analysis_with(Some(ext(vec![Tag::SongStructure(structure)])));
    analysis.phrases.expect("phrases")
}

/// Entries numbered from 1, a phrase every 32 beats, of `(kind, k1, k2, k3)`.
fn entries(kinds: &[(u16, u8, u8, u8)]) -> Vec<PhraseEntry> {
    (1..)
        .zip(kinds)
        .map(|(i, &(kind, k1, k2, k3))| {
            PhraseEntry::new(i, 1 + 32 * (i - 1), kind).with_flags(k1, k2, k3)
        })
        .collect()
}

fn kinds(phrases: &Phrases) -> Vec<PhraseKind> {
    phrases.phrases.iter().map(|p| p.kind).collect()
}

#[test]
fn high_mood_phrases_take_their_variant_from_k1_k2_and_k3() {
    let structure = SongStructure::new(
        1,
        0,
        400,
        entries(&[
            (1, 1, 0, 0),
            (1, 0, 0, 0),
            (2, 0, 0, 0),
            (2, 0, 0, 1),
            (2, 0, 1, 0),
            (3, 0, 0, 0),
            (5, 1, 0, 0),
            (5, 0, 0, 0),
            (6, 1, 0, 0),
            (6, 0, 0, 0),
            (4, 0, 0, 0),
        ]),
    );
    let phrases = phrases_of(structure);
    assert_eq!((phrases.mood, phrases.bank), (Mood::High, Bank::Default));
    assert_eq!(phrases.end_beat, 400);
    use PhraseKind::*;
    assert_eq!(
        kinds(&phrases),
        [
            Intro(1),
            Intro(2),
            Up(1),
            Up(2),
            Up(3),
            Down,
            Chorus(1),
            Chorus(2),
            Outro(1),
            Outro(2),
            Unknown(4),
        ]
    );
}

#[test]
fn mid_and_low_mood_phrases_map_by_kind() {
    let all: Vec<(u16, u8, u8, u8)> = (0..=11).map(|kind| (kind, 0, 0, 0)).collect();
    use PhraseKind::*;
    let mid = phrases_of(SongStructure::new(2, 0, 400, entries(&all)));
    assert_eq!(mid.mood, Mood::Mid);
    assert_eq!(
        kinds(&mid),
        [
            Unknown(0),
            Intro(1),
            Verse(1),
            Verse(2),
            Verse(3),
            Verse(4),
            Verse(5),
            Verse(6),
            Bridge,
            Chorus(1),
            Outro(1),
            Unknown(11),
        ]
    );
    let low = phrases_of(SongStructure::new(3, 0, 400, entries(&all)));
    assert_eq!(low.mood, Mood::Low);
    assert_eq!(
        kinds(&low),
        [
            Unknown(0),
            Intro(1),
            Verse(1),
            Verse(1),
            Verse(1),
            Verse(2),
            Verse(2),
            Verse(2),
            Bridge,
            Chorus(1),
            Outro(1),
            Unknown(11),
        ]
    );
    // An unknown mood leaves every kind unknown.
    let other = phrases_of(SongStructure::new(7, 0, 400, entries(&all[..2])));
    assert_eq!(other.mood, Mood::Unknown(7));
    assert_eq!(kinds(&other), [Unknown(0), Unknown(1)]);
}

#[test]
fn phrases_carry_their_beat_and_fill_in_and_the_bank_is_named() {
    let structure = SongStructure::new(
        2,
        3,
        96,
        vec![
            PhraseEntry::new(1, 1, 1).with_fill(1, 28),
            // A fill beat without the fill flag is no fill-in.
            PhraseEntry::new(2, 33, 9).with_fill(0, 60),
        ],
    );
    assert_eq!(
        phrases_of(structure),
        Phrases::new(
            Mood::Mid,
            Bank::Hot,
            96,
            vec![
                Phrase::new(1, PhraseKind::Intro(1), Some(28)),
                Phrase::new(33, PhraseKind::Chorus(1), None),
            ],
        )
    );
    let banks = [
        Bank::Default,
        Bank::Cool,
        Bank::Natural,
        Bank::Hot,
        Bank::Subtle,
        Bank::Warm,
        Bank::Vivid,
        Bank::Club1,
        Bank::Club2,
        Bank::Unknown(9),
    ];
    for (raw, bank) in (0..).zip(banks) {
        let phrases = phrases_of(SongStructure::new(1, raw, 0, vec![]));
        assert_eq!(phrases.bank, bank, "bank {raw}");
    }
}

/// What the builder can't write: dangling names, a date that is no date, and a path that
/// is no stick path.
#[test]
fn dangling_names_bad_dates_and_bad_paths_are_none() {
    let fields = TrackFields {
        title: "Title".into(),
        artist_id: ArtistId::new(99),
        color_id: ColorId::new(42),
        date_added: "yesterday".into(),
        analysis_date: "2026-02-30".into(),
        file_path: "Contents/relative.aiff".into(),
        file_type: FileType::Mp3,
        ..TrackFields::default()
    };
    let pdb = pdb_bytes(vec![track_row(1, fields)]);
    let stick = Stick::open(BTreeMap::from([(export_pdb_path(), pdb)])).unwrap();
    let info = stick.track(id(1)).unwrap();
    assert_eq!(info.title, text("Title"));
    assert_eq!((info.artist, info.color), (None, None));
    // A date that is no date is kept as stored.
    assert_eq!(
        (info.date_added, info.analysis_date),
        (
            Some(StickDate::Text("yesterday".into())),
            Some(StickDate::Text("2026-02-30".into()))
        )
    );
    assert_eq!((info.audio.path, info.audio.format), (None, FileType::Mp3));
}
