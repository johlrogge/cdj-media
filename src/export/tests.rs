use super::*;
use crate::anlz::{AnlzFile, Bands, Beat, ConstantGrid, CueList, Envelope, FourCc};
use crate::encoding::BeatInBar;
use crate::layout::{AnlzPath, ArtworkPath, audio_path_tag};
use crate::pdb::{ArtworkId, ExtDatabase, Pdb, PlaylistId};

/// Where rekordbox puts the database.
const EXPORT_PDB: &str = "/PIONEER/rekordbox/export.pdb";

fn date() -> ExportDate {
    ExportDate::new(2026, 11, 19).unwrap()
}

/// The export's `export.pdb`, loaded.
fn database(export: &Export) -> Database {
    let bytes = export.file(&export_pdb_path()).expect("an export.pdb");
    Database::from_pdb(&Pdb::from_bytes(bytes).expect("decodes")).expect("loads")
}

#[test]
fn an_export_date_is_a_calendar_date_written_yyyy_mm_dd() {
    let date = |y, m, d| ExportDate::new(y, m, d).map(|d| d.to_string());
    assert_eq!(date(2026, 1, 5).as_deref(), Some("2026-01-05"));
    assert_eq!(date(0, 12, 31).as_deref(), Some("0000-12-31"));
    assert_eq!(date(2024, 2, 29).as_deref(), Some("2024-02-29"));
    assert_eq!(date(2000, 2, 29).as_deref(), Some("2000-02-29"));
    for (y, m, d) in [
        (2023, 2, 29),
        (1900, 2, 29),
        (2026, 4, 31),
        (2026, 13, 1),
        (2026, 0, 1),
        (2026, 1, 0),
        (2026, 1, 32),
        (10_000, 1, 1),
    ] {
        assert_eq!(date(y, m, d), None, "{y}-{m}-{d}");
    }
}

#[test]
fn an_export_date_parses_from_yyyy_mm_dd_only() {
    let parsed = |text: &str| ExportDate::parse(text);
    assert_eq!(parsed("2026-01-05"), ExportDate::new(2026, 1, 5));
    assert_eq!(parsed("0000-12-31"), ExportDate::new(0, 12, 31));
    assert_eq!(parsed("2024-02-29"), ExportDate::new(2024, 2, 29));
    for text in [
        "",
        "2026-1-05",
        "2026-01-5",
        "26-01-05",
        "20260105",
        "2026/01/05",
        "2026-01-05 ",
        " 2026-01-05",
        "+026-01-05",
        "2026-+1-05",
        "2026-01-0a",
        "2026-02-30",
        "2026-13-01",
        "2026-00-10",
        "2026-01-05T00:00",
        "２０２６-01-05",
    ] {
        assert_eq!(parsed(text), None, "{text:?}");
    }
    for date in [date(), ExportDate::new(9999, 12, 31).unwrap()] {
        assert_eq!(parsed(&date.to_string()), Some(date));
    }
}

#[test]
fn an_empty_builder_gives_an_export_pdb_of_an_empty_database() {
    let export = ExportBuilder::new(date()).build().unwrap();
    let paths: Vec<&str> = export.files().map(|(p, _)| p.as_str()).collect();
    assert_eq!(paths, [EXPORT_PDB]);
    // Empty but for the creation date, the builder's date (ADR-022).
    let mut empty = Database::new();
    empty.set_creation_date(Some("2026-11-19"));
    assert_eq!(database(&export), empty);
    assert_eq!(export.audio_destinations().count(), 0);
}

/// Every export has the table 19 row (ADR-022): the export's track count and the builder's
/// date, which the CDJ-2000NXS needs for its INFO screen.
#[test]
fn the_export_pdb_has_the_database_info_row() {
    let mut builder = ExportBuilder::new(date());
    builder.add_track(track("A", "B", "1.aiff")).unwrap();
    builder.add_track(track("A", "B", "2.aiff")).unwrap();
    let export = builder.build().unwrap();
    let bytes = export.file(&export_pdb_path()).unwrap();
    let pdb = Pdb::from_bytes(bytes).unwrap();
    let rows: Vec<crate::pdb::DatabaseInfo> = pdb
        .table_pages(crate::pdb::ExportTable::History)
        .flat_map(|page| page.rows())
        .map(|raw| crate::pdb::DatabaseInfo::decode(&raw).unwrap())
        .collect();
    assert_eq!(rows, [crate::pdb::DatabaseInfo::new(2, "2026-11-19")]);
    assert_eq!(database(&export).creation_date(), Some("2026-11-19"));
}

#[test]
fn file_gives_the_bytes_at_a_path() {
    let export = small_export();
    for (path, bytes) in export.files() {
        assert_eq!(export.file(path), Some(bytes), "{path}");
    }
    let other = ContentPath::for_track("Other", "Album", "02.aiff");
    let absent = AnlzPath::for_content(&other, 0).unwrap().dat();
    assert_eq!(export.file(&absent), None);
}

/// `build` leaves the builder as it was, so a caller can go on, or retry.
#[test]
fn build_leaves_the_builder_usable() {
    let mut builder = ExportBuilder::new(date());
    let first = builder.build().unwrap();
    builder.add_track(track("A", "B", "1.aiff")).unwrap();
    let second = builder.build().unwrap();
    assert_eq!(first.files().count(), 1);
    let content = ContentPath::for_track("A", "B", "1.aiff");
    let dat = AnlzPath::for_content(&content, 0).unwrap().dat();
    assert!(second.file(&dat).is_some());
}

/// A track with only what a file needs.
fn track(artist: &str, album: &str, file_name: &str) -> NewTrack {
    NewTrack {
        title: "Title".into(),
        artist: artist.into(),
        album: album.into(),
        file_name: file_name.into(),
        file_size: 12_345_678,
        // 201,999.002 ms.
        frames: 8_908_156,
        sample_rate: 44_100,
        sample_depth: 16,
        bitrate: 1_411,
        ..NewTrack::default()
    }
}

/// The `.DAT` of track `id` in `export`, at its row's analysis path, decoded.
fn dat(export: &Export, id: TrackId) -> AnlzFile {
    let db = database(export);
    let path = StickPath::parse(db.track(id).expect("the track row").analysis_path())
        .expect("a stick path");
    let bytes = export.file(&path).expect("a .DAT");
    AnlzFile::from_bytes(bytes).expect("decodes")
}

#[test]
fn a_track_gets_a_row_a_dat_and_an_audio_destination_that_agree() {
    let mut builder = ExportBuilder::new(date());
    let id = builder
        .add_track(track("Björk", "Ålbum", "01 Ü.aiff"))
        .unwrap();
    let export = builder.build().unwrap();

    let content = ContentPath::for_track("Björk", "Ålbum", "01 Ü.aiff");
    let destinations: Vec<_> = export.audio_destinations().collect();
    assert_eq!(destinations, [(id, &content)]);
    let anlz = AnlzPath::for_content(&content, 0).unwrap();
    let (dat_path, ext_path) = (anlz.dat(), anlz.ext());
    let paths: Vec<&str> = export.files().map(|(p, _)| p.as_str()).collect();
    assert_eq!(paths, [dat_path.as_str(), ext_path.as_str(), EXPORT_PDB]);

    let db = database(&export);
    let row = db.track(id).expect("the track row");
    assert_eq!(row.file_path(), content.as_stick_path().as_str());
    assert_eq!(row.filename(), "01 Ü.aiff");
    assert_eq!(row.analysis_path(), dat_path.as_str());
    assert_eq!(row.title(), "Title");
    assert_eq!(db.artist_of(row).map(|a| a.name()), Some("Björk"));
    assert_eq!(db.album_of(row).map(|a| a.name()), Some("Ålbum"));
    assert_eq!(row.tempo(), Bpm::from_centi(0));
    assert_eq!(row.duration(), 201);
    assert_eq!(row.file_type(), FileType::Aiff);
    assert_eq!(
        (row.file_size(), row.sample_rate(), row.sample_depth()),
        (12_345_678, 44_100, 16)
    );
    assert_eq!(row.bitrate(), 1_411);
    assert_eq!(row.date_added(), Some("2026-11-19"));
    assert_eq!(row.analysis_date(), Some("2026-11-19"));

    // Grid::None and Waveform::Flat: an empty grid, no cues, the flat previews.
    let expected = AnlzFile::track_dat(
        audio_path_tag(&content),
        BeatGrid::new(vec![]),
        CueList::hot([]),
        CueList::memory([]),
        WaveformPreview::flat(2),
        TinyWaveformPreview::flat(1),
    )
    .unwrap();
    assert_eq!(dat(&export, id), expected);
    assert_eq!(dat(&export, id).path(), Some(row.file_path()));

    // Waveform::Flat: rekordbox's silent detail, 150 entries a second of the exact
    // length, 8,908,156 frames at 44.1 kHz: ceil(30,299.85).
    let expected = AnlzFile::track_ext(audio_path_tag(&content), WaveformDetail::flat(0, 30_300));
    assert_eq!(ext(&export, id), expected);
    let detail = ext(&export, id).waveform_detail().unwrap().clone();
    assert_eq!(detail.data(), vec![0xe0; 30_300]);
}

/// The `.EXT` next to the `.DAT` of track `id` in `export`, decoded.
fn ext(export: &Export, id: TrackId) -> AnlzFile {
    let db = database(export);
    let dat = db
        .track(id)
        .expect("the track row")
        .analysis_path()
        .to_owned();
    let path = dat.strip_suffix(".DAT").expect("a .DAT path").to_owned() + ".EXT";
    let path = StickPath::parse(&path).expect("a stick path");
    AnlzFile::from_bytes(export.file(&path).expect("an .EXT")).expect("decodes")
}

/// The `.EXT`'s cue lists are empty even when the track has cues, as rekordbox writes them
/// in every `.EXT` (ADR-020); the cues are in the `.DAT`.
#[test]
fn ext_cue_lists_are_empty_even_when_the_track_has_cues() {
    let mut builder = ExportBuilder::new(date());
    let id = builder
        .add_track(NewTrack {
            hot_cues: vec![(HotCueSlot::A, point(9))],
            memory_cues: vec![point(900), looped(50, 60)],
            ..track("A", "B", "c.aiff")
        })
        .unwrap();
    let export = builder.build().unwrap();
    let lists: Vec<crate::anlz::Tag> = ext(&export, id).tags_with(FourCc::PCOB).cloned().collect();
    assert_eq!(
        lists,
        [
            crate::anlz::Tag::Cues(CueList::hot([])),
            crate::anlz::Tag::Cues(CueList::memory([])),
        ]
    );
    assert_eq!(dat(&export, id).hot_cues().map(|l| l.cues().len()), Some(1));
}

/// Every track's `.EXT` holds its `.DAT`'s `PPTH`, empty cue lists, and a detail of
/// `WaveformDetail::entries_for` its frames.
#[test]
fn each_track_gets_an_ext_that_agrees_with_its_dat() {
    let mut builder = ExportBuilder::new(date());
    // At 44.1 kHz: 201,999 ms, 1 s, 21 ms, 133.9 ms (issue #2) and nothing.
    let lengths = [8_908_156, 44_100, 927, 5_905, 0];
    let ids: Vec<TrackId> = lengths
        .iter()
        .enumerate()
        .map(|(i, &frames)| {
            builder
                .add_track(NewTrack {
                    frames,
                    hot_cues: vec![(HotCueSlot::C, point(300)), (HotCueSlot::A, point(9))],
                    memory_cues: vec![point(900), looped(50, 60)],
                    ..track("A", "B", &format!("{i}.aiff"))
                })
                .unwrap()
        })
        .collect();
    let export = builder.build().unwrap();
    let empty = [
        crate::anlz::Tag::Cues(CueList::hot([])),
        crate::anlz::Tag::Cues(CueList::memory([])),
    ];
    let counts = [30_300, 150, 4, 21, 0];
    for ((&id, frames), count) in ids.iter().zip(lengths).zip(counts) {
        let (dat, ext) = (dat(&export, id), ext(&export, id));
        assert_eq!(ext.tags()[0], dat.tags()[0], "{frames} frames: PPTH");
        let lists: Vec<_> = ext.tags_with(FourCc::PCOB).cloned().collect();
        assert_eq!(lists, empty, "{frames} frames");
        let entries = ext.waveform_detail().unwrap().data().len();
        assert_eq!(Some(entries), WaveformDetail::entries_for(frames, 44_100));
        assert_eq!(entries, count, "{frames} frames");
    }
    assert_eq!(export.files().count(), 1 + 2 * ids.len());
}

/// Every tag reaches the row; names go through find-or-insert exactly as given, so one
/// name used twice is one record, and the track's own dates win over the builder's.
#[test]
fn tags_and_own_dates_reach_the_row() {
    let mut builder = ExportBuilder::new(date());
    let id = builder
        .add_track(NewTrack {
            album_artist: "Album Artist".into(),
            composer: "Composer".into(),
            remixer: "Remixer".into(),
            original_artist: "Björk".into(),
            genre: "Genre".into(),
            label: "Label".into(),
            key: "8A".into(),
            comment: "Comment".into(),
            mix_name: "Mix".into(),
            isrc: "GBAYE0601498".into(),
            year: 1997,
            track_number: 7,
            disc_number: 2,
            rating: 4,
            color: ColorId::new(3),
            date_added: ExportDate::new(2024, 1, 2),
            analysis_date: ExportDate::new(2024, 1, 3),
            release_date: "1997-09-22".into(),
            lyricist: "Lyricist".into(),
            message: "Message".into(),
            play_count: 12,
            ..track("Björk", "Ålbum", "01.aiff")
        })
        .unwrap();
    let db = database(&builder.build().unwrap());
    let row = db.track(id).unwrap();
    let name = |a: Option<&crate::pdb::model::Artist>| a.map(|a| a.name().to_owned());
    assert_eq!(name(db.artist_of(row)).as_deref(), Some("Björk"));
    assert_eq!(name(db.original_artist_of(row)).as_deref(), Some("Björk"));
    assert_eq!(row.artist_id(), row.original_artist_id());
    assert_eq!(name(db.composer_of(row)).as_deref(), Some("Composer"));
    assert_eq!(name(db.remixer_of(row)).as_deref(), Some("Remixer"));
    let album = db.album_of(row).unwrap();
    assert_eq!(album.name(), "Ålbum");
    assert_eq!(
        name(db.album_artist_of(album)).as_deref(),
        Some("Album Artist")
    );
    assert_eq!(db.genre_of(row).map(|g| g.name()), Some("Genre"));
    assert_eq!(db.label_of(row).map(|l| l.name()), Some("Label"));
    assert_eq!(db.key_of(row).map(|k| k.name()), Some("8A"));
    assert_eq!((row.comment(), row.mix_name()), ("Comment", "Mix"));
    assert_eq!(row.isrc(), Some("GBAYE0601498"));
    assert_eq!(
        (
            row.year(),
            row.track_number(),
            row.disc_number(),
            row.rating()
        ),
        (1997, 7, 2, 4)
    );
    assert_eq!(row.color_id(), ColorId::new(3));
    assert_eq!(row.date_added(), Some("2024-01-02"));
    assert_eq!(row.analysis_date(), Some("2024-01-03"));
    assert_eq!(row.release_date(), Some("1997-09-22"));
    assert_eq!(row.lyricist(), "Lyricist");
    assert_eq!(row.message(), "Message");
    assert_eq!(row.play_count(), 12);
    assert_eq!((db.artists().len(), db.albums().len()), (4, 1));
    assert_eq!(db.dangling_references().count(), 0);
}

/// Issue #8: the message reaches the row, and an empty one, the default, stays empty and
/// changes nothing: the export is the one built without setting it.
#[test]
fn the_message_reaches_the_row_and_an_empty_one_changes_nothing() {
    let mut builder = ExportBuilder::new(date());
    let id = builder
        .add_track(NewTrack {
            message: "Play me loud".into(),
            ..track("A", "B", "c.aiff")
        })
        .unwrap();
    let db = database(&builder.build().unwrap());
    assert_eq!(db.track(id).unwrap().message(), "Play me loud");

    let mut empty = ExportBuilder::new(date());
    let id = empty
        .add_track(NewTrack {
            message: String::new(),
            ..track("A", "B", "c.aiff")
        })
        .unwrap();
    let mut unset = ExportBuilder::new(date());
    unset.add_track(track("A", "B", "c.aiff")).unwrap();
    let built = empty.build().unwrap();
    assert_eq!(database(&built).track(id).unwrap().message(), "");
    // Not `assert_eq!`: the exports' bytes would flood the output.
    assert!(
        built == unset.build().unwrap(),
        "an empty message changed the export"
    );
}

fn my_tag(category: &str, name: &str) -> MyTagName {
    MyTagName {
        category: category.into(),
        name: name.into(),
    }
}

/// The export's `exportExt.pdb`, loaded.
fn ext_database(export: &Export) -> ExtDatabase {
    let bytes = export
        .file(&export_ext_pdb_path())
        .expect("an exportExt.pdb");
    ExtDatabase::from_pdb(&Pdb::from_bytes(bytes).expect("decodes")).expect("loads")
}

/// Issue #8: My Tags reach `exportExt.pdb`, names found or inserted in first-seen order.
#[test]
fn my_tags_reach_export_ext_pdb() {
    let mut builder = ExportBuilder::new(date());
    let a = builder
        .add_track(NewTrack {
            my_tags: vec![
                my_tag("Genre", "Techno"),
                my_tag("Mood", "Dark"),
                my_tag("Genre", "House"),
            ],
            ..track("A", "B", "a.aiff")
        })
        .unwrap();
    let untagged = builder.add_track(track("A", "B", "b.aiff")).unwrap();
    let c = builder
        .add_track(NewTrack {
            my_tags: vec![my_tag("Mood", "Dark"), my_tag("Genre", "Acid")],
            ..track("A", "B", "c.aiff")
        })
        .unwrap();
    let export = builder.build().unwrap();
    let ext = ext_database(&export);
    let names = |id| -> Vec<(String, String)> {
        ext.tags_of(id)
            .into_iter()
            .map(|t| {
                let category = ext.category_of(t).unwrap().name().to_owned();
                (category, t.name().to_owned())
            })
            .collect()
    };
    let pair = |c: &str, n: &str| (c.to_owned(), n.to_owned());
    // By category position, then tag position: first seen first.
    assert_eq!(
        names(a),
        [
            pair("Genre", "Techno"),
            pair("Genre", "House"),
            pair("Mood", "Dark")
        ]
    );
    assert_eq!(names(untagged), []);
    assert_eq!(names(c), [pair("Genre", "Acid"), pair("Mood", "Dark")]);
    let categories: Vec<&str> = ext.categories().map(|c| c.name()).collect();
    assert_eq!(categories, ["Genre", "Mood"]);
    assert_eq!(ext.dangling_references().count(), 0);
    // Every tagged track is a track of export.pdb.
    let db = database(&export);
    assert!(ext.tagged_tracks().all(|t| db.track(t).is_some()));
}

#[test]
fn a_tag_given_twice_to_a_track_is_one_link() {
    let mut builder = ExportBuilder::new(date());
    let id = builder
        .add_track(NewTrack {
            my_tags: vec![my_tag("Mood", "Dark"), my_tag("Mood", "Dark")],
            ..track("A", "B", "a.aiff")
        })
        .unwrap();
    let ext = ext_database(&builder.build().unwrap());
    let tags: Vec<&str> = ext.tags_of(id).into_iter().map(|t| t.name()).collect();
    assert_eq!(tags, ["Dark"]);
}

/// Exports without tags have no `exportExt.pdb`, and empty tag lists change nothing.
#[test]
fn an_export_without_tags_has_no_export_ext_pdb() {
    let mut builder = ExportBuilder::new(date());
    builder
        .add_track(NewTrack {
            my_tags: Vec::new(),
            ..track("A", "B", "a.aiff")
        })
        .unwrap();
    let export = builder.build().unwrap();
    assert_eq!(export.file(&export_ext_pdb_path()), None);
}

/// An empty category or tag name, or one too long for its row, is refused, and nothing
/// changes: the builder builds what it built before.
#[test]
fn empty_and_too_long_tag_names_are_refused() {
    let mut builder = ExportBuilder::new(date());
    builder
        .add_track(NewTrack {
            my_tags: vec![my_tag("Mood", "Dark")],
            ..track("A", "B", "a.aiff")
        })
        .unwrap();
    let before = builder.build().unwrap();
    let name = Err(EncodeError::ValueOutOfRange {
        context: "pdb ext tag name",
    });
    let long = "x".repeat(250);
    for (tags, expected) in [
        (vec![my_tag("", "Dark")], name.clone()),
        (vec![my_tag("Mood", "Warm"), my_tag("Mood", "")], name),
        (
            vec![my_tag("Mood", &long)],
            Err(EncodeError::LengthOverflow {
                context: "pdb ext tag string offset",
            }),
        ),
    ] {
        let result = builder.add_track(NewTrack {
            my_tags: tags,
            ..track("A", "B", "b.aiff")
        });
        assert_eq!(result, expected);
    }
    assert!(
        builder.build().unwrap() == before,
        "a refused track changed the export"
    );
}

#[test]
fn a_constant_grid_is_expanded_over_the_exact_duration() {
    let mut builder = ExportBuilder::new(date());
    let id = builder
        .add_track(NewTrack {
            // 1,999.002 ms at 44.1 kHz: the grid's length is 1,999 ms, rounded down.
            frames: 88_156,
            grid: Grid::Constant {
                first_beat: Millis::new(100),
                tempo: Bpm::from_centi(12_800),
            },
            ..track("A", "B", "c.aiff")
        })
        .unwrap();
    let export = builder.build().unwrap();
    let grid = ConstantGrid::new(
        Millis::new(100),
        Bpm::from_centi(12_800),
        Millis::new(1_999),
    )
    .unwrap();
    let expected = BeatGrid::constant_tempo(&grid);
    // Not padded nor cut to whole seconds: the beat at 1,975 ms is in.
    assert_eq!(expected.beats().len(), 5);
    assert_eq!(dat(&export, id).beat_grid(), Some(&expected));
    let db = database(&export);
    let row = db.track(id).unwrap();
    assert_eq!((row.tempo(), row.duration()), (Bpm::from_centi(12_800), 1));
}

#[test]
fn given_beats_and_previews_are_used_as_given() {
    let beat = |n, ms| Beat::new(n, Bpm::from_centi(12_050), Millis::new(ms));
    let grid = BeatGrid::new(vec![beat(BeatInBar::Three, 10), beat(BeatInBar::Four, 508)]);
    let preview = WaveformPreview::new(vec![0x21, 0x42, 0x63]);
    let tiny = TinyWaveformPreview::new(vec![7, 3]);
    // Not of the duration's length: used as given.
    let detail = WaveformDetail::new(vec![0xe0, 0x3f, 0x81]);
    let mut builder = ExportBuilder::new(date());
    let id = builder
        .add_track(NewTrack {
            grid: Grid::Beats(grid.clone()),
            waveform: Waveform::Previews(preview.clone(), tiny.clone(), detail.clone()),
            format: AudioFormat::Wav,
            ..track("A", "B", "c.wav")
        })
        .unwrap();
    let export = builder.build().unwrap();
    let file = dat(&export, id);
    assert_eq!(file.beat_grid(), Some(&grid));
    assert_eq!(file.waveform_preview(), Some(&preview));
    assert_eq!(file.tiny_waveform_preview(), Some(&tiny));
    assert_eq!(ext(&export, id).waveform_detail(), Some(&detail));
    let db = database(&export);
    let row = db.track(id).unwrap();
    assert_eq!(row.tempo(), Bpm::from_centi(12_050));
    assert_eq!(row.file_type(), FileType::Wav);
}

/// An envelope of `n` entries: a ramp, with bands whose high share rises along it.
fn envelope(n: u16) -> Envelope {
    let share = |i: u16| f32::from(i) / f32::from(n.max(2) - 1);
    let peak = (0..n).map(share).collect::<Vec<_>>();
    let bands = Bands {
        low: (0..n).map(|i| 1.0 - share(i)).collect(),
        mid: vec![0.5; usize::from(n)],
        high: peak.clone(),
    };
    Envelope::new(peak, Some(bands)).unwrap()
}

/// An envelope becomes the `.DAT`'s PWAV and PWV2 and the `.EXT`'s PWV3, mapped by the
/// `from_envelope` constructors.
#[test]
fn an_envelope_is_mapped_into_the_dat_and_the_ext() {
    // 1 s: 150 entries.
    let envelope = envelope(150);
    let mut builder = ExportBuilder::new(date());
    let id = builder
        .add_track(NewTrack {
            frames: 44_100,
            waveform: Waveform::Envelope(envelope.clone()),
            ..track("A", "B", "c.aiff")
        })
        .unwrap();
    let export = builder.build().unwrap();
    let file = dat(&export, id);
    let preview = WaveformPreview::from_envelope(&envelope);
    assert_ne!(preview, WaveformPreview::flat(2));
    assert_eq!(file.waveform_preview(), Some(&preview));
    assert_eq!(
        file.tiny_waveform_preview(),
        Some(&TinyWaveformPreview::from_envelope(&envelope))
    );
    assert_eq!(
        ext(&export, id).waveform_detail(),
        Some(&WaveformDetail::from_envelope(&envelope))
    );
}

/// An envelope of another length than the track's PWV3 is refused, before anything changes.
#[test]
fn an_envelope_of_another_length_than_the_duration_is_refused() {
    // `bad()` is 8,908,156 frames at 44.1 kHz long: 30,300 entries.
    assert_eq!(
        WaveformDetail::entries_for(bad().frames, bad().sample_rate),
        Some(30_300)
    );
    for n in [0, 30_299, 30_301] {
        let waveform = Waveform::Envelope(envelope(n));
        assert_refused(NewTrack { waveform, ..bad() }, "waveform envelope length");
    }
    // The right length is accepted.
    let waveform = Waveform::Envelope(envelope(30_300));
    let mut builder = ExportBuilder::new(date());
    assert!(builder.add_track(NewTrack { waveform, ..bad() }).is_ok());
}

/// Issue #2: an envelope of `ceil(frames · 150 / rate)` entries is accepted even where the
/// count from whole milliseconds is one fewer. 5,905 frames at 44.1 kHz are 133.9 ms: 21
/// entries, though `ceil(133 · 3 / 20)` is 20.
#[test]
fn an_envelope_counted_from_the_frames_is_accepted() {
    let short = |waveform| NewTrack {
        frames: 5_905,
        waveform,
        ..bad()
    };
    let mut builder = ExportBuilder::new(date());
    let added = builder.add_track(short(Waveform::Envelope(envelope(21))));
    assert!(added.is_ok(), "{added:?}");
    let waveform = Waveform::Envelope(envelope(20));
    assert_refused(short(waveform), "waveform envelope length");
}

/// The frames are counted at the sample rate, so a rate of 0 is refused.
#[test]
fn a_sample_rate_of_zero_is_refused() {
    for frames in [0, 44_100] {
        let track = NewTrack {
            frames,
            sample_rate: 0,
            ..bad()
        };
        assert_refused(track, "track sample rate");
    }
}

fn point(ms: u32) -> CueSpan {
    CueSpan::Point(Millis::new(ms))
}

fn looped(start: u32, end: u32) -> CueSpan {
    CueSpan::Loop {
        start: Millis::new(start),
        end: Millis::new(end),
    }
}

/// Cues keep the caller's order, unsorted, through `CueList::hot` and `CueList::memory`.
#[test]
fn cues_keep_the_callers_order() {
    let hot = vec![
        (HotCueSlot::C, point(300)),
        (HotCueSlot::A, looped(100, 200)),
    ];
    let memory = vec![point(900), looped(50, 60), point(100)];
    let mut builder = ExportBuilder::new(date());
    let id = builder
        .add_track(NewTrack {
            hot_cues: hot.clone(),
            memory_cues: memory.clone(),
            ..track("A", "B", "c.aiff")
        })
        .unwrap();
    let file = dat(&builder.build().unwrap(), id);
    assert_eq!(file.hot_cues(), Some(&CueList::hot(hot)));
    assert_eq!(file.memory_cues(), Some(&CueList::memory(memory)));
}

/// `bad` is refused with `ValueOutOfRange { context }`: see [`assert_refused_with`].
fn assert_refused(bad: NewTrack, context: &'static str) {
    assert_refused_with(bad, EncodeError::ValueOutOfRange { context });
}

/// `bad` is refused with `error`, and the builder is unchanged: it builds the same export,
/// and the next track gets the id, names and path it would have.
fn assert_refused_with(bad: NewTrack, error: EncodeError) {
    let context = format!("{error:?}");
    let mut builder = ExportBuilder::new(date());
    builder.add_track(track("A", "B", "1.aiff")).unwrap();
    let before = builder.clone();
    assert_eq!(builder.add_track(bad), Err(error), "{context}");
    // Not `assert_eq!`: the exports' bytes would flood the output.
    let unchanged = builder.clone().build().unwrap() == before.clone().build().unwrap();
    assert!(unchanged, "{context}: the export changed");
    let next = || track("New", "B", "2.aiff");
    let mut expected = before;
    let expected_id = expected.add_track(next()).unwrap();
    assert_eq!(builder.add_track(next()), Ok(expected_id), "{context}");
    let (built, expected) = (builder.build().unwrap(), expected.build().unwrap());
    let paths = |e: &Export| -> Vec<String> {
        e.audio_destinations()
            .map(|(_, p)| p.as_stick_path().to_string())
            .collect()
    };
    assert_eq!(paths(&built), paths(&expected), "{context}");
    assert!(
        built == expected,
        "{context}: the next track's export differs"
    );
}

/// A track that `assert_refused` would spot if it were half added: a new artist, and the
/// path the next track takes.
fn bad() -> NewTrack {
    track("New", "B", "2.aiff")
}

#[test]
fn a_duplicate_hot_cue_slot_is_refused() {
    let hot_cues = vec![(HotCueSlot::B, point(1)), (HotCueSlot::B, point(2))];
    assert_refused(NewTrack { hot_cues, ..bad() }, "hot cue slot");
    // Only A to C are hot cues of Phase 1; `Other(1)` would alias A.
    for other in [0, 1, 4] {
        let hot_cues = vec![(HotCueSlot::Other(other), point(1))];
        assert_refused(NewTrack { hot_cues, ..bad() }, "hot cue slot");
    }
}

#[test]
fn a_loop_that_does_not_end_after_its_start_is_refused() {
    for span in [looped(500, 500), looped(500, 499)] {
        let hot_cues = vec![(HotCueSlot::A, span)];
        assert_refused(NewTrack { hot_cues, ..bad() }, "cue loop end");
        let memory_cues = vec![point(1), span];
        assert_refused(
            NewTrack {
                memory_cues,
                ..bad()
            },
            "cue loop end",
        );
    }
}

#[test]
fn a_file_name_without_an_extension_is_refused() {
    for file_name in ["track", "", ".aiff", "track."] {
        let file_name = file_name.to_owned();
        assert_refused(NewTrack { file_name, ..bad() }, "audio file name");
    }
}

#[test]
fn a_constant_grid_of_tempo_zero_is_refused() {
    let grid = Grid::Constant {
        first_beat: Millis::new(0),
        tempo: Bpm::from_centi(0),
    };
    assert_refused(NewTrack { grid, ..bad() }, "grid tempo");
}

#[test]
fn a_duration_past_the_rows_seconds_is_refused() {
    // 65,536 s at 44.1 kHz.
    let too_long = 65_536 * 44_100;
    for frames in [too_long, u64::MAX] {
        assert_refused(NewTrack { frames, ..bad() }, "track duration");
    }
    let mut builder = ExportBuilder::new(date());
    let id = builder
        .add_track(NewTrack {
            frames: too_long - 1,
            ..bad()
        })
        .unwrap();
    let db = database(&builder.build().unwrap());
    assert_eq!(db.track(id).unwrap().duration(), u16::MAX);
}

/// The row's and the `.DAT`'s own errors, after the names and the path are known, still
/// leave the builder unchanged.
#[test]
fn row_and_dat_errors_leave_the_builder_unchanged() {
    let isrc = "Björk".to_owned();
    assert_refused(NewTrack { isrc, ..bad() }, "DeviceSQL ISRC text");
    let color = ColorId::new(256);
    assert_refused(NewTrack { color, ..bad() }, "pdb track color_id");
    let too_fast = Beat::new(BeatInBar::One, Bpm::from_centi(65_536), Millis::new(0));
    let grid = Grid::Beats(BeatGrid::new(vec![too_fast]));
    assert_refused(NewTrack { grid, ..bad() }, "PQTZ tempo");
}

/// A colour must be one of the database's colour rows, or `build` would refuse it as a
/// dangling reference.
#[test]
fn a_colour_the_database_has_no_row_for_is_refused() {
    for color in [9, 255] {
        let color = ColorId::new(color);
        assert_refused(NewTrack { color, ..bad() }, "track color");
    }
}

/// The error `Database::to_pdb` gives for a row that doesn't fit an empty page.
fn heap_overflow() -> EncodeError {
    EncodeError::LengthOverflow {
        context: "pdb page heap",
    }
}

/// A text whose UTF-16 form, 4,200 bytes, is longer than a page.
fn too_long() -> String {
    "ö".repeat(2_100)
}

/// A row that doesn't fit an empty page is refused by `add_track`, with the error
/// `to_pdb` would give, not later by `build`.
#[test]
fn a_row_too_big_for_a_page_is_refused() {
    let mut db = Database::new();
    db.add_track(TrackFields {
        comment: too_long(),
        ..TrackFields::default()
    })
    .unwrap();
    assert_eq!(
        db.to_pdb().map(drop),
        Err(heap_overflow()),
        "to_pdb's error"
    );
    let mut db = Database::new();
    db.find_or_insert_artist(&too_long());
    assert_eq!(
        db.to_pdb().map(drop),
        Err(heap_overflow()),
        "to_pdb's error"
    );

    assert_refused_with(
        NewTrack {
            comment: too_long(),
            ..bad()
        },
        heap_overflow(),
    );
    assert_refused_with(
        NewTrack {
            message: too_long(),
            ..bad()
        },
        heap_overflow(),
    );
    let names: [fn(&mut NewTrack) -> &mut String; 9] = [
        |t| &mut t.artist,
        |t| &mut t.album,
        |t| &mut t.album_artist,
        |t| &mut t.composer,
        |t| &mut t.remixer,
        |t| &mut t.original_artist,
        |t| &mut t.genre,
        |t| &mut t.label,
        |t| &mut t.key,
    ];
    for name in names {
        let mut track = bad();
        *name(&mut track) = too_long();
        assert_refused_with(track, heap_overflow());
    }
}

#[test]
fn a_cue_of_another_type_is_refused() {
    let other = CueSpan::Other {
        cue_type: 3,
        time: 1,
        loop_time: 2,
    };
    let hot_cues = vec![(HotCueSlot::A, other)];
    assert_refused(NewTrack { hot_cues, ..bad() }, "cue type");
    let memory_cues = vec![point(1), other];
    assert_refused(
        NewTrack {
            memory_cues,
            ..bad()
        },
        "cue type",
    );
}

/// The row's tempo is the constant grid's, even when the track is too short for a beat.
#[test]
fn a_constant_grid_without_beats_keeps_its_tempo() {
    let mut builder = ExportBuilder::new(date());
    let id = builder
        .add_track(NewTrack {
            // 50 ms at 44.1 kHz.
            frames: 2_205,
            grid: Grid::Constant {
                first_beat: Millis::new(100),
                tempo: Bpm::from_centi(12_800),
            },
            ..track("A", "B", "c.aiff")
        })
        .unwrap();
    let export = builder.build().unwrap();
    assert_eq!(
        dat(&export, id).beat_grid().map(|g| g.beats().len()),
        Some(0)
    );
    let db = database(&export);
    assert_eq!(db.track(id).unwrap().tempo(), Bpm::from_centi(12_800));
}

/// The row tempo and the number of `.DAT` beats of one track added with `grid` and `tempo`.
fn tempo_and_beats(grid: Grid, tempo: Option<Bpm>) -> (Bpm, Option<usize>) {
    let mut builder = ExportBuilder::new(date());
    let id = builder
        .add_track(NewTrack {
            grid,
            tempo,
            ..track("A", "B", "c.aiff")
        })
        .unwrap();
    let export = builder.build().unwrap();
    let beats = dat(&export, id).beat_grid().map(|g| g.beats().len());
    (database(&export).track(id).unwrap().tempo(), beats)
}

/// Without a grid, the row's tempo is the track's own, and the `.DAT`'s PQTZ stays empty
/// (issue #6).
#[test]
fn without_a_grid_the_row_tempo_is_the_tracks_tempo() {
    let tempo = Some(Bpm::from_centi(12_600));
    assert_eq!(
        tempo_and_beats(Grid::None, tempo),
        (Bpm::from_centi(12_600), Some(0))
    );
}

#[test]
fn without_a_grid_or_a_tempo_the_row_tempo_is_zero() {
    assert_eq!(
        tempo_and_beats(Grid::None, None),
        (Bpm::from_centi(0), Some(0))
    );
}

/// A grid's tempo wins over the track's own (issue #6).
#[test]
fn a_grids_tempo_wins_over_the_tracks_tempo() {
    let tempo = Some(Bpm::from_centi(12_600));
    let constant = Grid::Constant {
        first_beat: Millis::new(0),
        tempo: Bpm::from_centi(12_800),
    };
    assert_eq!(tempo_and_beats(constant, tempo).0, Bpm::from_centi(12_800));
    let beat = Beat::new(BeatInBar::One, Bpm::from_centi(12_750), Millis::new(0));
    let beats = Grid::Beats(BeatGrid::new(vec![beat]));
    assert_eq!(
        tempo_and_beats(beats, tempo),
        (Bpm::from_centi(12_750), Some(1))
    );
}

/// A tempo of 0 is refused, with or without a grid: it's no tempo, which is `None`.
#[test]
fn a_tempo_of_zero_is_refused() {
    let tempo = Some(Bpm::from_centi(0));
    assert_refused(NewTrack { tempo, ..bad() }, "tempo");
    let grid = Grid::Constant {
        first_beat: Millis::new(0),
        tempo: Bpm::from_centi(12_800),
    };
    assert_refused(
        NewTrack {
            grid,
            tempo,
            ..bad()
        },
        "tempo",
    );
}

/// The start of a JPEG file: SOI, then an APP0 marker.
const JPEG: [u8; 6] = [0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];

/// Each track with artwork gets its own artwork row, even for the same image, and the image
/// goes to the row's path as given.
#[test]
fn each_track_gets_its_own_artwork_row_and_file() {
    let image = JPEG.to_vec();
    let other = [&JPEG[..], b"other"].concat();
    let with = |artwork: Option<Vec<u8>>, file: &str| NewTrack {
        artwork,
        ..track("A", "B", file)
    };
    let mut builder = ExportBuilder::new(date());
    let ids = [
        builder
            .add_track(with(Some(image.clone()), "1.aiff"))
            .unwrap(),
        builder.add_track(with(None, "2.aiff")).unwrap(),
        builder
            .add_track(with(Some(image.clone()), "3.aiff"))
            .unwrap(),
        builder
            .add_track(with(Some(other.clone()), "4.aiff"))
            .unwrap(),
    ];
    let export = builder.build().unwrap();
    let db = database(&export);
    let artwork: Vec<Option<u32>> = ids
        .iter()
        .map(|&id| db.track(id).unwrap().artwork_id().map(|a| a.get()))
        .collect();
    assert_eq!(artwork, [Some(1), None, Some(2), Some(3)]);
    assert_eq!(db.artworks().len(), 3);
    for (id, bytes) in [(1, &image), (2, &image), (3, &other)] {
        let id = ArtworkId::new(id).unwrap();
        let path = ArtworkPath::for_artwork(id);
        assert_eq!(db.artwork(id).unwrap().path(), path.as_str());
        assert_eq!(export.file(&path), Some(bytes.as_slice()));
    }
    assert_eq!(export.files().count(), 1 + 2 * 4 + 3);
}

#[test]
fn artwork_that_is_not_a_jpeg_is_refused() {
    for artwork in [
        vec![],
        vec![0xff],
        vec![0x89, b'P', b'N', b'G'],
        vec![0xd8, 0xff],
    ] {
        let artwork = Some(artwork);
        assert_refused(NewTrack { artwork, ..bad() }, "artwork");
    }
}

#[test]
fn playlists_and_folders_hold_tracks_in_the_order_added() {
    let mut builder = ExportBuilder::new(date());
    let one = builder.add_track(track("A", "B", "1.aiff")).unwrap();
    let two = builder.add_track(track("A", "B", "2.aiff")).unwrap();
    let folder = builder.add_folder("Folder", None).unwrap();
    let playlist = builder.add_playlist("Set", Some(folder)).unwrap();
    for track in [two, one, two] {
        builder.add_to_playlist(playlist, track).unwrap();
    }
    assert_eq!(
        builder.add_playlist("Inside a playlist", Some(playlist)),
        Err(EncodeError::ValueOutOfRange {
            context: "pdb playlist parent_id"
        })
    );
    let db = database(&builder.build().unwrap());
    let nodes: Vec<_> = db
        .playlists()
        .map(|p| (p.id(), p.parent_id(), p.is_folder(), p.name().to_owned()))
        .collect();
    assert_eq!(
        nodes,
        [
            (folder, None, true, "Folder".to_owned()),
            (playlist, Some(folder), false, "Set".to_owned()),
        ]
    );
    let tracks: Vec<_> = db.playlist_tracks(playlist).collect();
    assert_eq!(tracks, [two, one, two]);
}

/// `add_to_playlist` refuses what `build` would: an entry naming a track or playlist the
/// export doesn't have, with the dangling reference `to_pdb` would report, and an entry in a
/// folder, which holds no tracks. The playlist is unchanged.
#[test]
fn add_to_playlist_refuses_what_the_export_does_not_have() {
    use crate::pdb::model::{Dangling, RecordId, Reference};

    let mut builder = ExportBuilder::new(date());
    let one = builder.add_track(track("A", "B", "1.aiff")).unwrap();
    let folder = builder.add_folder("Folder", None).unwrap();
    let playlist = builder.add_playlist("Set", Some(folder)).unwrap();
    builder.add_to_playlist(playlist, one).unwrap();

    let missing_track = TrackId::new(9).unwrap();
    let dangling = Dangling {
        from: RecordId::PlaylistEntry {
            playlist: Some(playlist),
            index: 2,
        },
        field: Reference::PlaylistEntryTrack,
        id: Some(RecordId::Track(missing_track)),
    };
    assert_eq!(
        builder.add_to_playlist(playlist, missing_track),
        Err(EncodeError::DanglingReference(dangling))
    );
    let missing_playlist = PlaylistId::new(7).unwrap();
    let dangling = Dangling {
        from: RecordId::PlaylistEntry {
            playlist: Some(missing_playlist),
            index: 1,
        },
        field: Reference::PlaylistEntryPlaylist,
        id: Some(RecordId::Playlist(missing_playlist)),
    };
    assert_eq!(
        builder.add_to_playlist(missing_playlist, one),
        Err(EncodeError::DanglingReference(dangling))
    );
    assert_eq!(
        builder.add_to_playlist(folder, one),
        Err(EncodeError::ValueOutOfRange {
            context: "pdb playlist entry playlist_id"
        })
    );
    let db = database(&builder.build().unwrap());
    assert_eq!(db.playlist_tracks(playlist).collect::<Vec<_>>(), [one]);
    assert_eq!(db.playlist_tracks(folder).count(), 0);
}

#[test]
fn a_dangling_playlist_parent_is_refused_at_build() {
    let mut builder = ExportBuilder::new(date());
    builder
        .add_playlist("Set", Some(PlaylistId::new(7).unwrap()))
        .unwrap();
    let err = builder.build().unwrap_err();
    assert!(matches!(err, EncodeError::DanglingReference(_)), "{err:?}");
}

/// A fresh directory under the system's temporary directory, removed on drop.
struct TempRoot(std::path::PathBuf);

impl TempRoot {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("cdj-media-export-{}-{name}", std::process::id()));
        // Left over from an aborted run of this process id: start afresh.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create a temporary directory");
        Self(dir)
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An export with a track, its artwork and a playlist.
fn small_export() -> Export {
    let mut builder = ExportBuilder::new(date());
    let id = builder
        .add_track(NewTrack {
            artwork: Some(JPEG.to_vec()),
            ..track("Björk", "Ålbum", "01 Ü.aiff")
        })
        .unwrap();
    let playlist = builder.add_playlist("Set", None).unwrap();
    builder.add_to_playlist(playlist, id).unwrap();
    builder.build().unwrap()
}

#[test]
fn write_to_writes_every_file_under_the_root() {
    let root = TempRoot::new("writes");
    let export = small_export();
    export.write_to(&root.0).unwrap();
    let mut written = 0;
    for (path, bytes) in export.files() {
        assert_eq!(std::fs::read(path.under(&root.0)).unwrap(), bytes, "{path}");
        written += 1;
    }
    assert_eq!(written, 4);
}

#[test]
fn write_to_refuses_and_overwrites_nothing_when_a_file_exists() {
    let root = TempRoot::new("refuses");
    let export = small_export();
    let pdb = export_pdb_path();
    let existing = pdb.under(&root.0);
    std::fs::create_dir_all(existing.parent().unwrap()).unwrap();
    std::fs::write(&existing, b"old").unwrap();

    let err = export.write_to(&root.0).unwrap_err();
    let crate::Error::Io(io) = &err else {
        panic!("not an I/O error: {err:?}");
    };
    assert_eq!(io.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&existing).unwrap(), b"old");
    for (path, _) in export.files().filter(|(p, _)| **p != pdb) {
        assert!(!path.under(&root.0).exists(), "{path} was written");
    }
}

/// Two file names whose paths under `/Contents/A/B/` hash to the same analysis folder, found
/// by search.
fn names_sharing_a_folder() -> (String, String) {
    let mut seen = std::collections::HashMap::new();
    for i in 0.. {
        let name = format!("{i}.aiff");
        let folder = crate::layout::anlz_folder(&ContentPath::for_track("A", "B", &name));
        if let Some(first) = seen.insert(folder, name.clone()) {
            return (first, name);
        }
    }
    unreachable!("200,003 folders")
}

/// Tracks whose paths hash to one folder share it, numbered in input order (ADR-019); a
/// refused track takes no number. Each `.DAT`'s `PPTH` names its own audio file.
#[test]
fn tracks_sharing_a_folder_get_numbered_files() {
    let (one, two) = names_sharing_a_folder();
    let (first_path, second_path) = (
        ContentPath::for_track("A", "B", &one),
        ContentPath::for_track("A", "B", &two),
    );
    let folder = crate::layout::anlz_folder(&first_path);
    assert_eq!(crate::layout::anlz_folder(&second_path), folder);

    let mut builder = ExportBuilder::new(date());
    let first = builder.add_track(track("A", "B", &one)).unwrap();
    let refused = NewTrack {
        grid: Grid::Constant {
            first_beat: Millis::new(0),
            tempo: Bpm::from_centi(0),
        },
        ..track("A", "B", &two)
    };
    assert!(builder.add_track(refused).is_err());
    let second = builder.add_track(track("A", "B", &two)).unwrap();
    let export = builder.build().unwrap();

    let db = database(&export);
    for (id, content, name) in [
        (first, &first_path, "ANLZ0000"),
        (second, &second_path, "ANLZ0001"),
    ] {
        let row = db.track(id).unwrap();
        assert_eq!(row.analysis_path(), format!("{folder}/{name}.DAT"));
        assert_eq!(row.file_path(), content.as_stick_path().as_str());
        assert_eq!(dat(&export, id).path(), Some(row.file_path()));
        assert_eq!(ext(&export, id).path(), Some(row.file_path()));
    }
    assert_eq!(export.files().count(), 1 + 2 * 2);
}

/// Paths that are the same file on FAT32 go through the allocator, in input order, and the
/// row, the `.DAT` and the destination all get the allocated path.
#[test]
fn colliding_tracks_get_distinct_allocated_paths() {
    let mut builder = ExportBuilder::new(date());
    let first = builder.add_track(track("ABBA", "Gold", "1.aiff")).unwrap();
    let second = builder.add_track(track("ABBA", "Gold", "1.aiff")).unwrap();
    let third = builder.add_track(track("Abba", "gold", "2.aiff")).unwrap();
    let export = builder.build().unwrap();

    let expected = [
        (first, "/Contents/ABBA/Gold/1.aiff", "1.aiff"),
        (second, "/Contents/ABBA/Gold/1 (2).aiff", "1 (2).aiff"),
        (third, "/Contents/ABBA/Gold/2.aiff", "2.aiff"),
    ];
    let destinations: Vec<_> = export
        .audio_destinations()
        .map(|(id, p)| (id, p.as_stick_path().as_str()))
        .collect();
    let paths: Vec<_> = expected.iter().map(|&(id, path, _)| (id, path)).collect();
    assert_eq!(destinations, paths);
    let db = database(&export);
    for (id, path, file_name) in expected {
        let row = db.track(id).unwrap();
        assert_eq!((row.file_path(), row.filename()), (path, file_name));
        assert_eq!(dat(&export, id).path(), Some(path));
    }
    // The names stay as given; only the path is spelled as the disk has it.
    assert_eq!(
        db.artist_of(db.track(third).unwrap()).unwrap().name(),
        "Abba"
    );
}
