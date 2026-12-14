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

#[test]
fn dangling_references_and_tags_of_missing_tracks_are_issues() {
    let fields = TrackFields {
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
    let expected_dangling = stick.database().dangling_references().next().unwrap();
    assert!(matches!(&issues[0], Issue::Dangling(d) if *d == expected_dangling));
    assert!(matches!(
        &issues[1],
        Issue::ExtDangling(ExtDangling::LinkTag { track, tag })
            if *track == id(1) && tag.get() == 7
    ));
    assert!(matches!(
        &issues[2],
        Issue::TaggedTrackMissing { track } if *track == id(5)
    ));
}

#[test]
fn issues_display_what_is_wrong() {
    use crate::pdb::model::{RecordId, Reference};
    let dangling = Dangling {
        from: RecordId::Track(id(3)),
        field: Reference::TrackArtist,
        id: Some(RecordId::Artist(ArtistId::new(9).unwrap())),
    };
    let ext = ExtDangling::LinkTag {
        track: id(3),
        tag: TagId::new(7).unwrap(),
    };
    let unreadable = ReadError::new("/PIONEER/rekordbox/exportExt.pdb", ReadErrorKind::Missing);
    let cases = [
        (Issue::Dangling(dangling), dangling.to_string()),
        (Issue::ExtDangling(ext), ext.to_string()),
        (
            Issue::TaggedTrackMissing { track: id(5) },
            "a My Tag link names a missing track 5".to_owned(),
        ),
        (
            Issue::Unreadable(unreadable),
            "/PIONEER/rekordbox/exportExt.pdb: missing".to_owned(),
        ),
        (
            Issue::UnreachablePlaylist { playlist: list(4) },
            "playlist 4 is not reachable from the root".to_owned(),
        ),
        (
            Issue::BadAudioPath {
                track: id(1),
                error: crate::layout::PathError::NotAbsolute,
            },
            "track 1's audio path is not a stick path: path is not absolute".to_owned(),
        ),
    ];
    for (issue, expected) in cases {
        assert_eq!(issue.to_string(), expected);
    }
}

/// Playlists the tree walk can't reach are issues, unless a dangling parent explains them.
#[test]
fn unreachable_playlists_are_issues() {
    use crate::pdb::PlaylistNode as NodeRow;
    use crate::pdb::model::Reference;
    let node = |id, parent, folder| {
        let parent = PlaylistId::new(parent);
        ExportRow::PlaylistNode(NodeRow::new(list(id), parent, 0, folder, "Name"))
    };
    let rows = vec![
        // Folders 1 and 2 are each other's parent.
        node(1, 2, true),
        node(2, 1, true),
        // Playlist 4 is in playlist 3, at the root.
        node(3, 0, false),
        node(4, 3, false),
        // Playlist 5's parent is missing: a dangling reference; folder 6 is in 5.
        node(5, 99, false),
        node(6, 5, true),
        // Reachable: folder 7 at the root, playlist 8 in it.
        node(7, 0, true),
        node(8, 7, false),
    ];
    let stick = Stick::open(BTreeMap::from([(export_pdb_path(), pdb_bytes(rows))])).unwrap();
    let issues = stick.issues();
    assert!(
        matches!(&issues[0], Issue::Dangling(d) if d.field == Reference::PlaylistParent),
        "{issues:?}"
    );
    let unreachable: Vec<u32> = issues[1..]
        .iter()
        .map(|issue| match issue {
            Issue::UnreachablePlaylist { playlist } => playlist.get(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(unreachable, [1, 2, 4, 6]);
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
        (*track, error),
        (id(1), &crate::layout::PathError::NotAbsolute)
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
        (Some(added), Some(analysed))
    );
    assert_eq!((info.track_number, info.disc_number), (Some(7), Some(2)));
    assert_eq!(info.play_count, 12);
    assert_eq!(info.tempo, Some(Bpm::from_centi(12_850)));
    // 8,908,156 frames at 44.1 kHz: 201.999 s.
    assert_eq!(info.duration_secs, 201);
}

#[test]
fn zero_numbers_are_none_and_dates_default_to_the_builders() {
    let info = read_back(track("A", "B", "1.aiff"));
    assert_eq!(info.year, None);
    assert_eq!(info.release_date, None);
    assert_eq!(
        (info.date_added, info.analysis_date),
        (Some(date()), Some(date()))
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
    assert!(matches!(stick.issues(), [Issue::Dangling(_)]));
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
    assert_eq!((info.date_added, info.analysis_date), (None, None));
    assert_eq!((info.audio.path, info.audio.format), (None, FileType::Mp3));
}
