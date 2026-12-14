//! Reading a stick in music terms (ADR-024).
//!
//! A [`StickSource`] supplies the stick's files: a mounted directory ([`DirectorySource`]),
//! an [`Export`](crate::export::Export) built in memory, a map of paths to bytes, or a
//! caller's own transport. [`Stick::open`] reads the databases; the rest is read on demand.
//!
//! Opening is lenient: only a stick without a usable `export.pdb` fails. Everything else
//! that is wrong is listed by [`Stick::issues`].

mod analysis;
mod artwork;
mod source;
mod track;

pub use analysis::{
    Bank, CueColor, HotCue, MemoryCue, Mood, Phrase, PhraseKind, Phrases, TrackAnalysis,
};
pub use artwork::{Artwork, ArtworkVariant, ImageFormat};
pub use source::{DirectorySource, StickSource};
pub use track::{AudioFile, ColorLabel, TrackColor, TrackInfo};

use std::collections::BTreeSet;
use std::fmt;

use crate::anlz::AnlzFile;
use crate::error::{ReadError, ReadErrorKind};
use crate::layout::{
    AnlzPath, ArtworkPath, MAX_ANLZ_INDEX, PathError, StickPath, export_ext_pdb_path,
    export_pdb_path,
};
use crate::pdb::ext::ExtDangling;
use crate::pdb::model::{Dangling, Playlist};
use crate::pdb::{Database, ExtDatabase, Pdb, PlaylistId, TrackId};

/// Something wrong with a stick that doesn't stop it from being read (ADR-024).
#[derive(Debug)]
#[non_exhaustive]
pub enum Issue {
    /// A reference of `export.pdb` names a record it doesn't have.
    Dangling(Dangling),
    /// A reference of `exportExt.pdb` names a record it doesn't have.
    ExtDangling(ExtDangling),
    /// A My Tag link names a track that `export.pdb` doesn't have.
    #[non_exhaustive]
    TaggedTrackMissing {
        /// The track the link names.
        track: TrackId,
    },
    /// A file that is there could not be read; for `exportExt.pdb`, the My Tags are then
    /// empty.
    Unreadable(ReadError),
    /// A playlist or folder that [`Stick::playlists`] doesn't reach from the root, and
    /// which no [`Dangling`] parent explains: a loop of parents, or a child of a playlist.
    #[non_exhaustive]
    UnreachablePlaylist {
        /// The playlist or folder left out.
        playlist: PlaylistId,
    },
    /// A track's audio file path is not a valid stick path, so
    /// [`AudioFile::path`] is `None`.
    #[non_exhaustive]
    BadAudioPath {
        /// The track.
        track: TrackId,
        /// Why the path is not a stick path.
        error: PathError,
    },
}

impl fmt::Display for Issue {
    /// What is wrong, e.g. `playlist 4 is not reachable from the root`; a reference's or a
    /// read error's own message.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Dangling(dangling) => dangling.fmt(f),
            Self::ExtDangling(dangling) => dangling.fmt(f),
            Self::TaggedTrackMissing { track } => {
                write!(f, "a My Tag link names a missing track {}", track.get())
            }
            Self::Unreadable(error) => error.fmt(f),
            Self::UnreachablePlaylist { playlist } => write!(
                f,
                "playlist {} is not reachable from the root",
                playlist.get()
            ),
            Self::BadAudioPath { track, error } => write!(
                f,
                "track {}'s audio path is not a stick path: {error}",
                track.get()
            ),
        }
    }
}

/// A node of the playlist tree: a folder or a playlist (ADR-024). A folder's path, such as
/// `Sets/2026/Warm`, is the chain of names from the root.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlaylistNode {
    /// The node's id, which tells apart nodes of one name and joins them to
    /// [`Stick::database`].
    pub id: PlaylistId,
    /// Its name.
    pub name: String,
    /// A folder and its children, or a playlist and its tracks.
    pub kind: PlaylistKind,
}

/// What a [`PlaylistNode`] holds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlaylistKind {
    /// A folder: its playlists and folders, in rekordbox's order.
    Folder(Vec<PlaylistNode>),
    /// A playlist: its tracks, in entry order, as the stick lists them. An entry naming a
    /// track the stick doesn't have is kept, and is an [`Issue`].
    Playlist(Vec<TrackId>),
}

impl PlaylistNode {
    /// The folder `id` named `name`, holding `children`.
    pub fn folder(id: PlaylistId, name: impl Into<String>, children: Vec<PlaylistNode>) -> Self {
        Self {
            id,
            name: name.into(),
            kind: PlaylistKind::Folder(children),
        }
    }

    /// The playlist `id` named `name`, of `tracks`.
    pub fn playlist(id: PlaylistId, name: impl Into<String>, tracks: Vec<TrackId>) -> Self {
        Self {
            id,
            name: name.into(),
            kind: PlaylistKind::Playlist(tracks),
        }
    }
}

/// A stick, read through a [`StickSource`] (ADR-024).
#[derive(Debug)]
pub struct Stick<S> {
    source: S,
    database: Database,
    ext: ExtDatabase,
    issues: Vec<Issue>,
}

impl<S: StickSource> Stick<S> {
    /// Opens the stick: reads `export.pdb`, which it must have, and `exportExt.pdb`, which
    /// older exports don't. Dangling references, playlists the tree leaves out, audio paths
    /// that are no stick paths, tag links to missing tracks and an `exportExt.pdb` that
    /// can't be read are [`issues`](Self::issues).
    ///
    /// # Errors
    ///
    /// A [`ReadError`] naming `export.pdb`: [`Missing`](ReadErrorKind::Missing) when the
    /// stick doesn't have it, [`Io`](ReadErrorKind::Io) when the source fails, and
    /// [`Decode`](ReadErrorKind::Decode) when it doesn't decode, two of its records having
    /// the same id included.
    pub fn open(source: S) -> Result<Self, ReadError> {
        let path = export_pdb_path();
        let bytes = read_file(&source, &path)?
            .ok_or_else(|| ReadError::new(path.as_str(), ReadErrorKind::Missing))?;
        let database = Pdb::from_bytes(&bytes)
            .and_then(|pdb| Database::from_pdb(&pdb))
            .map_err(|e| ReadError::new(path.as_str(), ReadErrorKind::Decode(e)))?;
        let mut issues: Vec<Issue> = database
            .dangling_references()
            .map(Issue::Dangling)
            .collect();
        issues.extend(
            unreachable_playlists(&database)
                .into_iter()
                .map(|playlist| Issue::UnreachablePlaylist { playlist }),
        );
        issues.extend(database.tracks().filter_map(|track| {
            let path = track.file_path();
            let error = StickPath::parse(path).err().filter(|_| !path.is_empty())?;
            Some(Issue::BadAudioPath {
                track: track.id(),
                error,
            })
        }));
        let ext = match read_ext(&source) {
            Ok(ext) => ext,
            Err(e) => {
                issues.push(Issue::Unreadable(e));
                ExtDatabase::new()
            }
        };
        issues.extend(ext.dangling_references().map(Issue::ExtDangling));
        issues.extend(
            ext.tagged_tracks()
                .filter(|&track| database.track(track).is_none())
                .map(|track| Issue::TaggedTrackMissing { track }),
        );
        Ok(Self {
            source,
            database,
            ext,
            issues,
        })
    }

    /// Every track, in id order.
    pub fn tracks(&self) -> impl ExactSizeIterator<Item = TrackInfo> + '_ {
        self.database
            .tracks()
            .map(|t| track::track_info(&self.database, &self.ext, t))
    }

    /// The track `id`; `None` when the stick has no such track.
    pub fn track(&self, id: TrackId) -> Option<TrackInfo> {
        let track = self.database.track(id)?;
        Some(track::track_info(&self.database, &self.ext, track))
    }

    /// The playlist tree: the root's folders and playlists, each level in rekordbox's sort
    /// order.
    pub fn playlists(&self) -> Vec<PlaylistNode> {
        self.children_of(None)
    }

    /// The children of folder `parent`, or of the root for `None`, by sort order, then id.
    /// Only nodes whose chain of parents reaches the root are reached, so the recursion
    /// ends: a node whose parent is missing, or a loop of parents, is never visited.
    fn children_of(&self, parent: Option<PlaylistId>) -> Vec<PlaylistNode> {
        let mut children: Vec<&Playlist> = self
            .database
            .playlists()
            .filter(|p| p.parent_id() == parent)
            .collect();
        children.sort_by_key(|p| (p.sort_order(), p.id()));
        children
            .into_iter()
            .map(|p| {
                if p.is_folder() {
                    let children = self.children_of(Some(p.id()));
                    PlaylistNode::folder(p.id(), p.name(), children)
                } else {
                    let tracks = self.database.playlist_tracks(p.id()).collect();
                    PlaylistNode::playlist(p.id(), p.name(), tracks)
                }
            })
            .collect()
    }

    /// The artwork of track `id`: the large `_m` image when the stick has it, else the image
    /// the artwork row names.
    ///
    /// `Ok(None)` when the stick has no track `id`, or the track has no artwork, or its
    /// artwork row is missing (an [`Issue`]).
    ///
    /// # Errors
    ///
    /// A [`ReadError`] naming the artwork row's path: [`Missing`](ReadErrorKind::Missing)
    /// when the stick has neither image, [`BadPath`](ReadErrorKind::BadPath) when the path
    /// is not a valid stick path, and [`Io`](ReadErrorKind::Io), naming the image read,
    /// when the source fails.
    pub fn artwork(&self, id: TrackId) -> Result<Option<Artwork>, ReadError> {
        let db = &self.database;
        let Some(row) = db.track(id).and_then(|track| db.artwork_of(track)) else {
            return Ok(None);
        };
        let standard = StickPath::parse(row.path())
            .map_err(|e| ReadError::new(row.path(), ReadErrorKind::BadPath(e)))?;
        let candidates = [
            (ArtworkPath::large(&standard), ArtworkVariant::Large),
            (Some(standard.clone()), ArtworkVariant::Standard),
        ];
        for (path, variant) in candidates {
            let Some(path) = path else { continue };
            if let Some(bytes) = read_file(&self.source, &path)? {
                let format = ImageFormat::sniff(&bytes);
                return Ok(Some(Artwork {
                    bytes,
                    format,
                    variant,
                }));
            }
        }
        Err(ReadError::new(standard.as_str(), ReadErrorKind::Missing))
    }

    /// The beat grid, cues and phrases of track `id`, from its `.DAT` file and the `.EXT`
    /// beside it (ADR-024, ADR-025).
    ///
    /// The `.EXT` is the chosen `.DAT`'s sibling: the same path with the extension `EXT`.
    /// A missing `.EXT` is no error: the cues then come from the `.DAT` and there are no
    /// phrases (see [`TrackAnalysis`]).
    ///
    /// The file is the one at the row's analysis path (slot 14) if its `PPTH` names the
    /// track's audio file; otherwise the first of `ANLZ0000.DAT`, `ANLZ0001.DAT`, … in the
    /// folder hashed from the audio path (ADR-019), up to the first number the stick
    /// doesn't have, whose `PPTH` does. That finds the files of colliding paths and files
    /// a player wrote.
    ///
    /// `Ok(None)` when the stick has no track `id`, or the track has no analysis path and
    /// no file names it.
    ///
    /// # Errors
    ///
    /// [`Io`](ReadErrorKind::Io), naming the file being read, as soon as the source fails.
    /// Otherwise, when no file names the track, in this order:
    /// 1. slot 14's own error, naming slot 14's path: [`BadPath`](ReadErrorKind::BadPath)
    ///    when it is no stick path, [`Missing`](ReadErrorKind::Missing) when the stick
    ///    doesn't have the file, [`Decode`](ReadErrorKind::Decode) when it doesn't decode,
    ///    [`OtherTrack`](ReadErrorKind::OtherTrack) when its `PPTH` names another audio file;
    /// 2. when slot 14 is empty, the first numbered file that doesn't decode, as
    ///    [`Decode`](ReadErrorKind::Decode) naming that file. Numbered files of other
    ///    tracks are no error.
    ///
    /// Once a `.DAT` names the track, its `.EXT` that the source fails to read is
    /// [`Io`](ReadErrorKind::Io), and one that doesn't decode is
    /// [`Decode`](ReadErrorKind::Decode), both naming the `.EXT`; the `.DAT`'s cues are not
    /// used instead.
    pub fn analysis(&self, id: TrackId) -> Result<Option<TrackAnalysis>, ReadError> {
        let Some(track) = self.database.track(id) else {
            return Ok(None);
        };
        let audio = track.file_path();
        let slot_14 = track.analysis_path();
        // Slot 14's own problem, when it names a file that isn't the track's.
        let mut slot_14_error = None;
        if !slot_14.is_empty() {
            match StickPath::parse(slot_14) {
                Ok(path) => match read_file(&self.source, &path)? {
                    Some(bytes) => match analysis_in(&path, &bytes, audio) {
                        Ok(dat) => return self.with_ext(&path, &dat).map(Some),
                        Err(e) => slot_14_error = Some(e),
                    },
                    None => {
                        slot_14_error = Some(ReadError::new(slot_14, ReadErrorKind::Missing));
                    }
                },
                Err(e) => {
                    slot_14_error = Some(ReadError::new(slot_14, ReadErrorKind::BadPath(e)));
                }
            }
        }
        // The first numbered file that doesn't decode; others' files are no error.
        let mut decode_error = None;
        if !audio.is_empty() {
            for index in 0..=MAX_ANLZ_INDEX {
                let Some(path) = AnlzPath::for_audio_path(audio, index).map(|p| p.dat()) else {
                    break;
                };
                let Some(bytes) = read_file(&self.source, &path)? else {
                    break;
                };
                match analysis_in(&path, &bytes, audio) {
                    Ok(dat) => return self.with_ext(&path, &dat).map(Some),
                    Err(e) if matches!(e.kind, ReadErrorKind::Decode(_)) => {
                        decode_error.get_or_insert(e);
                    }
                    Err(_) => {}
                }
            }
        }
        match slot_14_error.or(decode_error) {
            Some(e) => Err(e),
            None => Ok(None),
        }
    }

    /// The analysis of the `.DAT` file `dat` at `dat_path`, with its sibling `.EXT` when the
    /// stick has it.
    ///
    /// # Errors
    ///
    /// A [`ReadError`] naming the `.EXT`: [`Io`](ReadErrorKind::Io) when the source fails,
    /// [`Decode`](ReadErrorKind::Decode) when it doesn't decode.
    fn with_ext(&self, dat_path: &StickPath, dat: &AnlzFile) -> Result<TrackAnalysis, ReadError> {
        let Some(path) = ext_sibling(dat_path) else {
            return Ok(TrackAnalysis::from_files(dat, None));
        };
        let ext = match read_file(&self.source, &path)? {
            Some(bytes) => Some(
                AnlzFile::from_bytes(&bytes)
                    .map_err(|e| ReadError::new(path.as_str(), ReadErrorKind::Decode(e)))?,
            ),
            None => None,
        };
        Ok(TrackAnalysis::from_files(dat, ext.as_ref()))
    }

    /// What is wrong with the stick, found when it was opened.
    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    /// The `export.pdb` database: the low-level view.
    pub fn database(&self) -> &Database {
        &self.database
    }

    /// The My Tags of `exportExt.pdb`; empty when the stick has none or it can't be read.
    pub fn ext_database(&self) -> &ExtDatabase {
        &self.ext
    }

    /// The source the stick is read from.
    pub fn source(&self) -> &S {
        &self.source
    }
}

/// The decoded `.DAT` file at `path`, `bytes`, if its `PPTH` is `audio`.
///
/// # Errors
///
/// A [`ReadError`] naming `path`: [`ReadErrorKind::Decode`] when the file doesn't decode,
/// [`ReadErrorKind::OtherTrack`] when its `PPTH` names another audio file.
fn analysis_in(path: &StickPath, bytes: &[u8], audio: &str) -> Result<AnlzFile, ReadError> {
    let file = AnlzFile::from_bytes(bytes)
        .map_err(|e| ReadError::new(path.as_str(), ReadErrorKind::Decode(e)))?;
    if file.path() != Some(audio) {
        return Err(ReadError::new(path.as_str(), ReadErrorKind::OtherTrack));
    }
    Ok(file)
}

/// The `.EXT` beside the `.DAT` at `dat`: the same path with the extension `EXT`.
fn ext_sibling(dat: &StickPath) -> Option<StickPath> {
    let path = dat.as_str();
    let name = dat.file_name();
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let folder = path.strip_suffix(name)?;
    StickPath::parse(&format!("{folder}{stem}.EXT")).ok()
}

/// The playlists and folders, in id order, that the walk from the root through folders
/// never reaches, leaving out those whose parent is missing (a [`Dangling`] reference).
fn unreachable_playlists(db: &Database) -> Vec<PlaylistId> {
    let mut reached = BTreeSet::new();
    let mut pending = vec![None];
    while let Some(parent) = pending.pop() {
        for child in db.playlists().filter(|p| p.parent_id() == parent) {
            if reached.insert(child.id()) && child.is_folder() {
                pending.push(Some(child.id()));
            }
        }
    }
    db.playlists()
        .filter(|p| !reached.contains(&p.id()))
        .filter(|p| {
            p.parent_id()
                .is_none_or(|parent| db.playlist(parent).is_some())
        })
        .map(Playlist::id)
        .collect()
}

/// The file at `path`, `None` when the stick doesn't have it.
///
/// # Errors
///
/// [`ReadErrorKind::Io`] naming `path` when the source fails.
fn read_file<S: StickSource>(source: &S, path: &StickPath) -> Result<Option<Vec<u8>>, ReadError> {
    source
        .read(path)
        .map_err(|e| ReadError::new(path.as_str(), ReadErrorKind::Io(e)))
}

/// The My Tags of `exportExt.pdb`; empty when the stick has none.
///
/// # Errors
///
/// A [`ReadError`] naming `exportExt.pdb` when it can't be read or doesn't decode.
fn read_ext<S: StickSource>(source: &S) -> Result<ExtDatabase, ReadError> {
    let path = export_ext_pdb_path();
    let Some(bytes) = read_file(source, &path)? else {
        return Ok(ExtDatabase::new());
    };
    Pdb::from_bytes(&bytes)
        .and_then(|pdb| ExtDatabase::from_pdb(&pdb))
        .map_err(|e| ReadError::new(path.as_str(), ReadErrorKind::Decode(e)))
}

#[cfg(test)]
mod tests;
