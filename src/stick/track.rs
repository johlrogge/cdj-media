//! [`TrackInfo`]: a track in music terms, built on demand from the databases (ADR-024).

use std::fmt;

use crate::encoding::Bpm;
use crate::export::{ExportDate, MyTagName};
use crate::layout::StickPath;
use crate::pdb::model::Track;
use crate::pdb::{ColorId, Database, ExtDatabase, FileType, TrackId};

/// What the stick says about one track (ADR-024). It mirrors
/// [`NewTrack`](crate::export::NewTrack), so a stick built and read back can be compared
/// field by field.
///
/// Text is `None` when it is empty, not set, or names a record the stick doesn't have.
/// Left out: the analysis path, the artwork and the publish and autoload flags, which are
/// reachable through [`Stick::database`](super::Stick::database).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrackInfo {
    /// The track's id: a handle that joins playlists to tracks.
    pub id: TrackId,
    /// Title.
    pub title: Option<String>,
    /// Artist.
    pub artist: Option<String>,
    /// Album.
    pub album: Option<String>,
    /// The album's artist.
    pub album_artist: Option<String>,
    /// Original artist.
    pub original_artist: Option<String>,
    /// Remixer.
    pub remixer: Option<String>,
    /// Composer.
    pub composer: Option<String>,
    /// Lyricist.
    pub lyricist: Option<String>,
    /// Label.
    pub label: Option<String>,
    /// Mix name.
    pub mix_name: Option<String>,
    /// Genre.
    pub genre: Option<String>,
    /// Musical key, as stored, e.g. `"8A"` or `"Am"`.
    pub key: Option<String>,
    /// Colour label.
    pub color: Option<TrackColor>,
    /// Rating, 0 (unrated) to 5.
    pub rating: u8,
    /// My Tags, in rekordbox's order: by category, then by tag within it. A tag whose
    /// category is missing is left out (see [`Issue`](super::Issue)).
    pub my_tags: Vec<MyTagName>,
    /// Year; `None` for 0.
    pub year: Option<u16>,
    /// Release date, as stored.
    pub release_date: Option<String>,
    /// Date added: a date, or the text as stored when it is no `YYYY-MM-DD` date; `None`
    /// only when empty or not set.
    pub date_added: Option<StickDate>,
    /// Analysis date, as [`date_added`](Self::date_added).
    pub analysis_date: Option<StickDate>,
    /// Track number; `None` for 0.
    pub track_number: Option<u32>,
    /// Disc number; `None` for 0.
    pub disc_number: Option<u16>,
    /// Play count.
    pub play_count: u16,
    /// Tempo; `None` for 0.
    pub tempo: Option<Bpm>,
    /// Duration in whole seconds, as stored.
    pub duration_secs: u16,
    /// Comment.
    pub comment: Option<String>,
    /// Message.
    pub message: Option<String>,
    /// ISRC.
    pub isrc: Option<String>,
    /// The audio file.
    pub audio: AudioFile,
}

/// A track's audio file, as `export.pdb` records it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AudioFile {
    /// Where the file is on the stick; `None` when the row's path is empty or not a valid
    /// stick path. The one path [`TrackInfo`] gives: the caller reads the audio.
    pub path: Option<StickPath>,
    /// The file's format.
    pub format: FileType,
    /// The file's size in bytes.
    pub file_size: u32,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Bitrate in kbit/s.
    pub bitrate: u32,
    /// Sample depth in bits.
    pub sample_depth: u16,
}

/// A track's colour label.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrackColor {
    /// Which colour it is.
    pub label: ColorLabel,
    /// Its name, as the stick holds it.
    pub name: String,
}

/// The colour of a [`TrackColor`]: rekordbox's eight, by id, or another id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColorLabel {
    /// Id 1.
    Pink,
    /// Id 2.
    Red,
    /// Id 3.
    Orange,
    /// Id 4.
    Yellow,
    /// Id 5.
    Green,
    /// Id 6.
    Aqua,
    /// Id 7.
    Blue,
    /// Id 8.
    Purple,
    /// Any other id.
    Other(u16),
}

impl ColorLabel {
    /// The colour of id `id`.
    pub const fn from_id(id: ColorId) -> Self {
        match id.get() {
            1 => Self::Pink,
            2 => Self::Red,
            3 => Self::Orange,
            4 => Self::Yellow,
            5 => Self::Green,
            6 => Self::Aqua,
            7 => Self::Blue,
            8 => Self::Purple,
            other => Self::Other(other),
        }
    }

    /// The colour's id: the inverse of [`from_id`](Self::from_id).
    pub const fn id(self) -> u16 {
        match self {
            Self::Pink => 1,
            Self::Red => 2,
            Self::Orange => 3,
            Self::Yellow => 4,
            Self::Green => 5,
            Self::Aqua => 6,
            Self::Blue => 7,
            Self::Purple => 8,
            Self::Other(other) => other,
        }
    }
}

/// A date as a track row holds it: a valid `YYYY-MM-DD` date, or any other text, kept as
/// stored so nothing is lost (ADR-024, amendment).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum StickDate {
    /// A valid `YYYY-MM-DD` date.
    Date(ExportDate),
    /// Any other text, as stored; never empty.
    Text(String),
}

impl StickDate {
    /// The date `text` holds: [`Date`](Self::Date) when [`ExportDate::parse`] reads it,
    /// [`Text`](Self::Text) otherwise; `None` for empty text.
    pub fn parse(text: &str) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        Some(match ExportDate::parse(text) {
            Some(date) => Self::Date(date),
            None => Self::Text(text.to_owned()),
        })
    }

    /// The date, when it is one; `None` for [`Text`](Self::Text).
    pub fn date(&self) -> Option<ExportDate> {
        match self {
            Self::Date(date) => Some(*date),
            Self::Text(_) => None,
        }
    }
}

impl fmt::Display for StickDate {
    /// `YYYY-MM-DD` for a date, the text as stored otherwise.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Date(date) => date.fmt(f),
            Self::Text(text) => f.write_str(text),
        }
    }
}

/// `text` as an owned string; `None` when it is empty.
fn non_empty(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_owned())
}

/// `n`; `None` for 0.
fn non_zero<T: PartialEq + Default>(n: T) -> Option<T> {
    (n != T::default()).then_some(n)
}

/// The My Tags of `track`, in rekordbox's order, leaving out tags whose category is
/// missing.
pub(super) fn my_tag_names(ext: &ExtDatabase, track: TrackId) -> Vec<MyTagName> {
    ext.tags_of(track)
        .into_iter()
        .filter_map(|tag| {
            let category = ext.category_of(tag)?;
            Some(MyTagName {
                category: category.name().to_owned(),
                name: tag.name().to_owned(),
            })
        })
        .collect()
}

/// The [`TrackInfo`] of `track`.
pub(super) fn track_info(db: &Database, ext: &ExtDatabase, track: &Track) -> TrackInfo {
    let artist = |a: Option<&crate::pdb::model::Artist>| a.and_then(|a| non_empty(a.name()));
    let album = db.album_of(track);
    let my_tags = my_tag_names(ext, track.id());
    TrackInfo {
        id: track.id(),
        title: non_empty(track.title()),
        artist: artist(db.artist_of(track)),
        album: album.and_then(|a| non_empty(a.name())),
        album_artist: artist(album.and_then(|a| db.album_artist_of(a))),
        original_artist: artist(db.original_artist_of(track)),
        remixer: artist(db.remixer_of(track)),
        composer: artist(db.composer_of(track)),
        lyricist: non_empty(track.lyricist()),
        label: db.label_of(track).and_then(|l| non_empty(l.name())),
        mix_name: non_empty(track.mix_name()),
        genre: db.genre_of(track).and_then(|g| non_empty(g.name())),
        key: db.key_of(track).and_then(|k| non_empty(k.name())),
        color: db.color_of(track).map(|c| TrackColor {
            label: ColorLabel::from_id(c.id()),
            name: c.name().to_owned(),
        }),
        rating: track.rating(),
        my_tags,
        year: non_zero(track.year()),
        release_date: track.release_date().and_then(non_empty),
        date_added: track.date_added().and_then(StickDate::parse),
        analysis_date: track.analysis_date().and_then(StickDate::parse),
        track_number: non_zero(track.track_number()),
        disc_number: non_zero(track.disc_number()),
        play_count: track.play_count(),
        tempo: (track.tempo().centi() != 0).then_some(track.tempo()),
        duration_secs: track.duration(),
        comment: non_empty(track.comment()),
        message: non_empty(track.message()),
        isrc: track.isrc().and_then(non_empty),
        audio: AudioFile {
            path: StickPath::parse(track.file_path()).ok(),
            format: track.file_type(),
            file_size: track.file_size(),
            sample_rate: track.sample_rate(),
            bitrate: track.bitrate(),
            sample_depth: track.sample_depth(),
        },
    }
}
