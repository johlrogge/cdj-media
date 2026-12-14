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

pub use analysis::TrackAnalysis;
pub use artwork::{Artwork, ArtworkVariant, ImageFormat};
pub use source::{DirectorySource, StickSource};
pub use track::{AudioFile, ColorLabel, TrackColor, TrackInfo};

use crate::anlz::AnlzFile;
use crate::error::{ReadError, ReadErrorKind};
use crate::layout::{
    AnlzPath, ArtworkPath, MAX_ANLZ_INDEX, StickPath, export_ext_pdb_path, export_pdb_path,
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
    TaggedTrackMissing {
        /// The track the link names.
        track: TrackId,
    },
    /// A file that is there could not be read; for `exportExt.pdb`, the My Tags are then
    /// empty.
    Unreadable(ReadError),
}

/// A node of the playlist tree: a folder or a playlist (ADR-024). A folder's path, such as
/// `Sets/2026/Warm`, is the chain of names from the root.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlaylistNode {
    /// A folder of playlists and folders.
    Folder {
        /// Its name.
        name: String,
        /// Its playlists and folders, in rekordbox's order.
        children: Vec<PlaylistNode>,
    },
    /// A playlist of tracks.
    Playlist {
        /// Its name.
        name: String,
        /// Its tracks, in entry order, as the stick lists them: an entry naming a track the
        /// stick doesn't have is kept, and is an [`Issue`].
        tracks: Vec<TrackId>,
    },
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
    /// older exports don't. Dangling references, tag links to missing tracks and an
    /// `exportExt.pdb` that can't be read are [`issues`](Self::issues).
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
                let name = p.name().to_owned();
                if p.is_folder() {
                    let children = self.children_of(Some(p.id()));
                    PlaylistNode::Folder { name, children }
                } else {
                    let tracks = self.database.playlist_tracks(p.id()).collect();
                    PlaylistNode::Playlist { name, tracks }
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

    /// The beat grid and cues of track `id`, from its `.DAT` file (ADR-024).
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
    /// A [`ReadError`]: [`Io`](ReadErrorKind::Io) naming the file being read when the
    /// source fails; [`Decode`](ReadErrorKind::Decode) naming the first file that didn't
    /// decode, when no file names the track; otherwise, when the row has an analysis path
    /// but no file names the track, [`BadPath`](ReadErrorKind::BadPath) or
    /// [`Missing`](ReadErrorKind::Missing) naming that path.
    pub fn analysis(&self, id: TrackId) -> Result<Option<TrackAnalysis>, ReadError> {
        let Some(track) = self.database.track(id) else {
            return Ok(None);
        };
        let audio = track.file_path();
        let slot_14 = track.analysis_path();
        // Why no file was found, if one should have been: the first file that didn't
        // decode, else the slot 14 path's problem.
        let mut decode_error = None;
        let mut slot_14_error = None;
        if !slot_14.is_empty() {
            match StickPath::parse(slot_14) {
                Ok(path) => {
                    if let Some(bytes) = read_file(&self.source, &path)? {
                        if let Some(found) = matching(&path, &bytes, audio, &mut decode_error) {
                            return Ok(Some(found));
                        }
                    }
                    slot_14_error = Some(ReadError::new(slot_14, ReadErrorKind::Missing));
                }
                Err(e) => {
                    slot_14_error = Some(ReadError::new(slot_14, ReadErrorKind::BadPath(e)));
                }
            }
        }
        if !audio.is_empty() {
            for index in 0..=MAX_ANLZ_INDEX {
                let Some(path) = AnlzPath::for_audio_path(audio, index).map(|p| p.dat()) else {
                    break;
                };
                let Some(bytes) = read_file(&self.source, &path)? else {
                    break;
                };
                if let Some(found) = matching(&path, &bytes, audio, &mut decode_error) {
                    return Ok(Some(found));
                }
            }
        }
        match decode_error.or(slot_14_error) {
            Some(e) => Err(e),
            None => Ok(None),
        }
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

/// The analysis in `bytes`, the `.DAT` file at `path`, if its `PPTH` is `audio`. A file
/// that doesn't decode is kept in `decode_error`, the first one only.
fn matching(
    path: &StickPath,
    bytes: &[u8],
    audio: &str,
    decode_error: &mut Option<ReadError>,
) -> Option<TrackAnalysis> {
    match AnlzFile::from_bytes(bytes) {
        Ok(file) => (file.path() == Some(audio)).then(|| TrackAnalysis::from_file(&file)),
        Err(e) => {
            decode_error
                .get_or_insert_with(|| ReadError::new(path.as_str(), ReadErrorKind::Decode(e)));
            None
        }
    }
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
