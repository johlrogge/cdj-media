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
mod issues;
mod playlists;
mod source;
mod track;

pub use analysis::{
    Bank, CueColor, HotCue, MemoryCue, Mood, Phrase, PhraseKind, Phrases, TrackAnalysis,
};
pub use artwork::{Artwork, ArtworkVariant, ImageFormat};
pub use issues::{Issue, Misplacement, NodeKind, PlaylistName, TrackDetail, TrackName};
pub use playlists::{PlaylistKind, PlaylistNode};
pub use source::{DirectorySource, StickSource};
pub use track::{AudioFile, ColorLabel, StickDate, TrackColor, TrackInfo};

use crate::anlz::AnlzFile;
use crate::error::{ReadError, ReadErrorKind};
use crate::layout::{
    AnlzPath, ArtworkPath, MAX_ANLZ_INDEX, StickPath, export_ext_pdb_path, export_pdb_path,
};
use crate::pdb::{Database, ExtDatabase, Pdb, TrackId};

use playlists::Tree;

/// A stick, read through a [`StickSource`] (ADR-024).
#[derive(Debug)]
pub struct Stick<S> {
    source: S,
    database: Database,
    ext: ExtDatabase,
    tree: Tree,
    issues: Vec<Issue>,
}

impl<S: StickSource> Stick<S> {
    /// Opens the stick: reads `export.pdb`, which it must have, and `exportExt.pdb`, which
    /// older exports don't. References to records the stick doesn't have, playlists shown
    /// at the top level because the stick puts them where they can't be shown, audio paths
    /// that are no stick paths, My Tags of missing tracks or categories, and an
    /// `exportExt.pdb` that can't be read are [`issues`](Self::issues), in music terms.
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
        let (ext, unreadable) = match read_ext(&source) {
            Ok(ext) => (ext, None),
            Err(e) => (ExtDatabase::new(), Some(e)),
        };
        let tree = Tree::new(&database);
        let issues = issues::find(&database, &ext, unreadable, &tree);
        Ok(Self {
            source,
            database,
            ext,
            tree,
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

    /// The playlist tree, with every playlist and folder of the stick placed exactly once.
    ///
    /// The top level holds the root's own folders and playlists, in rekordbox's sort order
    /// (then by id), followed by the nodes the stick puts where they can't be shown, by id:
    /// a node whose folder is missing, a node inside a playlist, and the node of lowest id
    /// of a loop of folders. Each of those is an [`Issue::PlaylistMoved`]. Within a folder,
    /// children follow rekordbox's sort order, then id.
    pub fn playlists(&self) -> Vec<PlaylistNode> {
        self.tree.nodes(&self.database)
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

    /// What is wrong with the stick, found when it was opened, in music terms and in
    /// [`Issue`]'s order. The raw references are
    /// [`database().dangling_references()`](Database::dangling_references) and
    /// [`ext_database().dangling_references()`](ExtDatabase::dangling_references).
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
