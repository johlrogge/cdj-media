//! [`Issue`]: what is wrong with a stick, in music terms (ADR-024 amendment).

use std::collections::BTreeSet;
use std::fmt;

use crate::error::ReadError;
use crate::layout::{PathError, StickPath};
use crate::pdb::ext::ExtDangling;
use crate::pdb::model::{Dangling, RecordId, Reference};
use crate::pdb::{
    AlbumId, ArtistId, ArtworkId, ColorId, Database, ExtDatabase, GenreId, KeyId, LabelId,
    PlaylistId, TagId, TrackId,
};

use super::playlists::Tree;
use super::track::my_tag_names;

/// A track, named by its title and artist when the stick has them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TrackName {
    /// The track's id, which joins it to [`Stick::database`](super::Stick::database).
    pub id: TrackId,
    /// Its title; `None` when empty, or when the stick doesn't have the track.
    pub title: Option<String>,
    /// Its artist's name; `None` when it has none, or it is empty or missing.
    pub artist: Option<String>,
}

impl TrackName {
    /// The name of track `id` in `db`: its title and artist, as far as `db` has them.
    pub(super) fn of(db: &Database, id: TrackId) -> Self {
        let non_empty = |s: &str| (!s.is_empty()).then(|| s.to_owned());
        let track = db.track(id);
        Self {
            id,
            title: track.and_then(|t| non_empty(t.title())),
            artist: track
                .and_then(|t| db.artist_of(t))
                .and_then(|a| non_empty(a.name())),
        }
    }
}

impl fmt::Display for TrackName {
    /// `track 'Warm' by Bicep`, `track 'Warm'` without an artist, `an untitled track`
    /// without a title (`an untitled track by Bicep` with an artist).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.title {
            Some(title) => write!(f, "track '{title}'")?,
            None => f.write_str("an untitled track")?,
        }
        match &self.artist {
            Some(artist) => write!(f, " by {artist}"),
            None => Ok(()),
        }
    }
}

/// A detail of a track that names a record the stick doesn't have: which detail, with the
/// id it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TrackDetail {
    /// The artist.
    Artist(ArtistId),
    /// The composer.
    Composer(ArtistId),
    /// The original artist.
    OriginalArtist(ArtistId),
    /// The remixer.
    Remixer(ArtistId),
    /// The album.
    Album(AlbumId),
    /// The genre.
    Genre(GenreId),
    /// The label.
    Label(LabelId),
    /// The key.
    Key(KeyId),
    /// The colour.
    Color(ColorId),
    /// The artwork.
    Artwork(ArtworkId),
}

impl TrackDetail {
    /// The detail a track's dangling reference names; `None` for other references, and for
    /// an id of the wrong table. Every [`Reference`] is listed, so a new one must be
    /// placed here.
    pub(super) fn of(dangling: &Dangling) -> Option<Self> {
        use RecordId as I;
        use Reference as R;
        let id = dangling.id?;
        let artist = || match id {
            I::Artist(artist) => Some(artist),
            _ => None,
        };
        Some(match dangling.field {
            R::TrackArtist => Self::Artist(artist()?),
            R::TrackComposer => Self::Composer(artist()?),
            R::TrackOriginalArtist => Self::OriginalArtist(artist()?),
            R::TrackRemixer => Self::Remixer(artist()?),
            R::TrackAlbum => match id {
                I::Album(album) => Self::Album(album),
                _ => return None,
            },
            R::TrackGenre => match id {
                I::Genre(genre) => Self::Genre(genre),
                _ => return None,
            },
            R::TrackLabel => match id {
                I::Label(label) => Self::Label(label),
                _ => return None,
            },
            R::TrackKey => match id {
                I::Key(key) => Self::Key(key),
                _ => return None,
            },
            R::TrackColor => match id {
                I::Color(color) => Self::Color(color),
                _ => return None,
            },
            R::TrackArtwork => match id {
                I::Artwork(artwork) => Self::Artwork(artwork),
                _ => return None,
            },
            R::AlbumArtist
            | R::PlaylistParent
            | R::PlaylistEntryTrack
            | R::PlaylistEntryPlaylist => return None,
        })
    }
}

/// A playlist or folder, named by its path in [`Stick::playlists`](super::Stick::playlists).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlaylistName {
    /// The node's id, which joins it to [`Stick::database`](super::Stick::database).
    pub id: PlaylistId,
    /// The names from the top level down to the node's own, as
    /// [`Stick::playlists`](super::Stick::playlists) places it: a node shown at the top
    /// level has the path `[name]`.
    pub path: Vec<String>,
    /// A folder or a playlist.
    pub kind: NodeKind,
}

/// Whether a [`PlaylistName`] names a folder or a playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NodeKind {
    /// A folder.
    Folder,
    /// A playlist.
    Playlist,
}

/// Why a playlist or folder is shown at the top level of
/// [`Stick::playlists`](super::Stick::playlists).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Misplacement {
    /// It is in a folder the stick doesn't have: the parent id it names.
    MissingFolder(PlaylistId),
    /// It is inside a playlist, which can't hold playlists or folders: that playlist.
    InPlaylist(PlaylistName),
    /// It is in a loop of folders, each inside the next, and has the loop's lowest id.
    FolderLoop,
}

/// Something wrong with a stick that doesn't stop it from being read, in music terms
/// (ADR-024 and its amendment). Each issue names what is wrong (a track by its title and
/// artist, a playlist by its path) and carries the raw ids.
///
/// [`Stick::issues`](super::Stick::issues) lists them in this order: track details, album
/// artists, moved playlists by id, playlist entries by playlist then position, entries of
/// missing playlists, bad audio paths, an unreadable `exportExt.pdb`, My Tag issues, and
/// tagged tracks the stick doesn't have.
///
/// The raw references stay reachable through
/// [`Database::dangling_references`] and
/// [`ExtDatabase::dangling_references`].
#[derive(Debug)]
#[non_exhaustive]
pub enum Issue {
    /// A track names an artist, album, genre or other detail the stick doesn't have; the
    /// track shows without it.
    #[non_exhaustive]
    MissingTrackDetail {
        /// The track.
        track: TrackName,
        /// The detail, with the id it names.
        detail: TrackDetail,
    },
    /// An album names an artist the stick doesn't have.
    #[non_exhaustive]
    MissingAlbumArtist {
        /// The album.
        album: AlbumId,
        /// Its name; `None` when empty.
        name: Option<String>,
        /// The artist id it names.
        artist: ArtistId,
    },
    /// A playlist or folder is shown at the top level of
    /// [`Stick::playlists`](super::Stick::playlists), because the stick puts it where it
    /// can't be shown.
    #[non_exhaustive]
    PlaylistMoved {
        /// The node, at its path at the top level.
        playlist: PlaylistName,
        /// Why it is shown at the top level.
        reason: Misplacement,
    },
    /// A playlist lists a track the stick doesn't have.
    #[non_exhaustive]
    MissingPlaylistTrack {
        /// The playlist.
        playlist: PlaylistName,
        /// The entry's place in the playlist, from 1.
        position: u32,
        /// The track the entry names; `None` when the entry names track 0.
        track: Option<TrackId>,
    },
    /// Playlist entries name a playlist the stick doesn't have, or playlist 0: one issue
    /// per such playlist, which covers its entries' missing tracks too.
    #[non_exhaustive]
    EntriesOfMissingPlaylist {
        /// The playlist the entries name; `None` for 0.
        playlist: Option<PlaylistId>,
        /// The entries' tracks, in entry order, leaving out entries of track 0.
        tracks: Vec<TrackId>,
    },
    /// A My Tag is in a category the stick doesn't have, so no track shows it.
    #[non_exhaustive]
    MissingMyTagCategory {
        /// The tag.
        tag: TagId,
        /// The tag's name.
        name: String,
        /// The category id it names.
        category: TagId,
    },
    /// A track has a My Tag the stick doesn't have.
    #[non_exhaustive]
    MissingMyTag {
        /// The track; only its id when `track_missing`.
        track: TrackName,
        /// The tag id the track's link names.
        tag: TagId,
        /// Whether `export.pdb` doesn't have the track either; it then shows as `a track
        /// the stick doesn't have`, and is also a [`TaggedTrackMissing`](Self::TaggedTrackMissing).
        track_missing: bool,
    },
    /// My Tags are linked to a track that `export.pdb` doesn't have.
    #[non_exhaustive]
    TaggedTrackMissing {
        /// The track the links name.
        track: TrackId,
        /// The names of its tags the stick has, in rekordbox's order.
        tags: Vec<String>,
    },
    /// `exportExt.pdb` is there but could not be read, so the My Tags are empty.
    Unreadable(ReadError),
    /// A track's audio file path is not a valid stick path, so
    /// [`AudioFile::path`](super::AudioFile::path) is `None`.
    #[non_exhaustive]
    BadAudioPath {
        /// The track.
        track: TrackName,
        /// Why the path is not a stick path.
        error: PathError,
    },
}

/// The issues of a stick of `db` and `ext`, whose playlist tree is `tree`, in [`Issue`]'s
/// order; `unreadable` is the error of an `exportExt.pdb` that could not be read.
pub(super) fn find(
    db: &Database,
    ext: &ExtDatabase,
    unreadable: Option<ReadError>,
    tree: &Tree,
) -> Vec<Issue> {
    let dangling: Vec<Dangling> = db
        .dangling_references()
        .filter(|d| d.field != Reference::PlaylistParent)
        .collect();
    let mut issues = Vec::new();
    // Track details and album artists.
    // Every reference is listed, so a new one must be placed here.
    issues.extend(dangling.iter().filter_map(|d| {
        use Reference as R;
        match d.field {
            R::TrackArtist
            | R::TrackComposer
            | R::TrackOriginalArtist
            | R::TrackRemixer
            | R::TrackAlbum
            | R::TrackGenre
            | R::TrackLabel
            | R::TrackKey
            | R::TrackColor
            | R::TrackArtwork => {
                let RecordId::Track(track) = d.from else {
                    return None;
                };
                Some(Issue::MissingTrackDetail {
                    track: TrackName::of(db, track),
                    detail: TrackDetail::of(d)?,
                })
            }
            R::AlbumArtist => {
                let (RecordId::Album(album), Some(RecordId::Artist(artist))) = (d.from, d.id)
                else {
                    return None;
                };
                Some(Issue::MissingAlbumArtist {
                    album,
                    name: db
                        .album(album)
                        .map(|a| a.name())
                        .filter(|name| !name.is_empty())
                        .map(str::to_owned),
                    artist,
                })
            }
            // Moved playlists and playlist entries follow below.
            R::PlaylistParent | R::PlaylistEntryTrack | R::PlaylistEntryPlaylist => None,
        }
    }));
    issues.extend(tree.lifted().iter().filter_map(|(&id, reason)| {
        Some(Issue::PlaylistMoved {
            playlist: tree.name(db, id)?,
            reason: reason.clone(),
        })
    }));
    // Entries of present playlists, by playlist then position.
    issues.extend(
        dangling
            .iter()
            .filter(|d| d.field == Reference::PlaylistEntryTrack)
            .filter_map(|d| {
                let RecordId::PlaylistEntry { playlist, index } = d.from else {
                    return None;
                };
                Some(Issue::MissingPlaylistTrack {
                    playlist: tree.name(db, playlist?)?,
                    position: index,
                    track: match d.id {
                        Some(RecordId::Track(track)) => Some(track),
                        _ => None,
                    },
                })
            }),
    );
    // Entries of missing playlists, one issue per playlist; 0 first.
    let missing: BTreeSet<Option<PlaylistId>> = dangling
        .iter()
        .filter(|d| d.field == Reference::PlaylistEntryPlaylist)
        .filter_map(|d| match d.from {
            RecordId::PlaylistEntry { playlist, .. } => Some(playlist),
            _ => None,
        })
        .collect();
    for playlist in missing {
        let tracks = db.entries_of(playlist).iter().flatten().copied().collect();
        issues.push(Issue::EntriesOfMissingPlaylist { playlist, tracks });
    }
    issues.extend(db.tracks().filter_map(|track| {
        let path = track.file_path();
        let error = StickPath::parse(path).err().filter(|_| !path.is_empty())?;
        Some(Issue::BadAudioPath {
            track: TrackName::of(db, track.id()),
            error,
        })
    }));
    issues.extend(unreadable.map(Issue::Unreadable));
    issues.extend(ext.dangling_references().map(|d| match d {
        ExtDangling::TagCategory { tag, category } => {
            let name = ext.tag(tag).map_or("", |t| t.name());
            Issue::MissingMyTagCategory {
                tag,
                name: name.to_owned(),
                category,
            }
        }
        ExtDangling::LinkTag { track, tag } => Issue::MissingMyTag {
            track: TrackName::of(db, track),
            tag,
            track_missing: db.track(track).is_none(),
        },
    }));
    for track in ext.tagged_tracks().filter(|&t| db.track(t).is_none()) {
        let tags = my_tag_names(ext, track);
        let tags = tags.into_iter().map(|tag| tag.name).collect();
        issues.push(Issue::TaggedTrackMissing { track, tags });
    }
    issues
}

impl fmt::Display for Issue {
    /// What is wrong, in music terms, e.g. `playlist 'Sets/Warm' lists a track the stick
    /// doesn't have at position 3`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const MISSING: &str = "the stick doesn't have";
        const TOP: &str = "so it is shown at the top level";
        match self {
            Self::MissingTrackDetail { track, detail } => {
                write!(f, "{track} names {detail} {MISSING}")
            }
            Self::MissingAlbumArtist { name, .. } => {
                match name {
                    Some(name) => write!(f, "album '{name}'")?,
                    None => f.write_str("an untitled album")?,
                }
                write!(f, " names an artist {MISSING}")
            }
            Self::PlaylistMoved { playlist, reason } => match reason {
                Misplacement::MissingFolder(_) => {
                    write!(f, "{playlist} is in a folder {MISSING}, {TOP}")
                }
                Misplacement::InPlaylist(parent) => {
                    write!(f, "{playlist} is inside {parent}, {TOP}")
                }
                Misplacement::FolderLoop => write!(f, "{playlist} is in a loop of folders, {TOP}"),
            },
            Self::MissingPlaylistTrack {
                playlist, position, ..
            } => write!(
                f,
                "{playlist} lists a track {MISSING} at position {position}"
            ),
            Self::EntriesOfMissingPlaylist { tracks, .. } => {
                let n = tracks.len();
                let s = if n == 1 { "" } else { "s" };
                write!(f, "a playlist {MISSING} lists {n} track{s}")
            }
            Self::MissingMyTagCategory { name, .. } => write!(
                f,
                "My Tag '{name}' is in a category {MISSING}, so no track shows it"
            ),
            Self::MissingMyTag {
                track,
                track_missing,
                ..
            } => {
                if *track_missing {
                    write!(f, "a track {MISSING}")?;
                } else {
                    write!(f, "{track}")?;
                }
                write!(f, " has a My Tag {MISSING}")
            }
            Self::TaggedTrackMissing { tags, .. } => {
                write!(f, "a track {MISSING} ")?;
                if tags.is_empty() {
                    return f.write_str("has My Tags");
                }
                f.write_str("is tagged ")?;
                for (i, tag) in tags.iter().enumerate() {
                    let comma = if i == 0 { "" } else { ", " };
                    write!(f, "{comma}'{tag}'")?;
                }
                Ok(())
            }
            Self::Unreadable(error) => write!(f, "the stick's My Tags could not be read: {error}"),
            Self::BadAudioPath { track, error } => write!(
                f,
                "{track} has an audio file path the stick can't use: {error}"
            ),
        }
    }
}

impl fmt::Display for PlaylistName {
    /// `playlist 'Sets/Warm'` or `folder 'Sets'`: the kind and the path joined with `/`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.kind {
            NodeKind::Folder => "folder",
            NodeKind::Playlist => "playlist",
        };
        write!(f, "{kind} '{}'", self.path.join("/"))
    }
}

impl fmt::Display for TrackDetail {
    /// The detail with its article, as in `names an artist`: `an artist`, `a composer`,
    /// `an original artist`, `a remixer`, `an album`, `a genre`, `a label`, `a key`,
    /// `a colour` or `artwork`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Artist(_) => "an artist",
            Self::Composer(_) => "a composer",
            Self::OriginalArtist(_) => "an original artist",
            Self::Remixer(_) => "a remixer",
            Self::Album(_) => "an album",
            Self::Genre(_) => "a genre",
            Self::Label(_) => "a label",
            Self::Key(_) => "a key",
            Self::Color(_) => "a colour",
            Self::Artwork(_) => "artwork",
        })
    }
}
