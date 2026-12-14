//! The stick's path layout: where audio, analysis and artwork files go.
//!
//! Pure path logic: nothing here touches a file system.
//!
//! - [`StickPath`]: a validated, FAT32-safe absolute path on the stick.
//! - [`ContentPath`]: a track's audio file, `/Contents/<artist>/<album>/<file name>`, the
//!   track row's file path (slot 20). Its last component is the filename (slot 19).
//! - [`AnlzPath`]: a track's analysis files under `/PIONEER/USBANLZ/`, numbered in the
//!   folder [`anlz_folder`] hashes from its audio file's path (ADR-019). Its `.DAT` path is
//!   the analysis path (slot 14).
//! - [`ArtworkPath`]: an artwork image under `/PIONEER/Artwork/`, derived from the artwork
//!   id: what the artwork row holds.
//! - [`ContentPathAllocator`]: makes the content paths of one stick distinct, as FAT32
//!   compares them (ADR-010).
//! - [`export_pdb_path`]: where `export.pdb` goes, and [`export_ext_pdb_path`] where
//!   `exportExt.pdb` goes.
//! - [`audio_path_tag`]: the `PPTH` tag of the analysis files, which repeats the file path.

mod allocator;
mod anlz;
mod artwork;
mod content;
mod stick_path;

pub use allocator::ContentPathAllocator;
pub use anlz::{AnlzPath, MAX_ANLZ_INDEX, anlz_folder};
pub use artwork::ArtworkPath;
pub use content::ContentPath;
pub use stick_path::{MAX_COMPONENT_UNITS, MAX_PATH_UNITS, PathError, StickPath};

use crate::anlz::AudioPath;

/// The path of the database, `/PIONEER/rekordbox/export.pdb`.
pub fn export_pdb_path() -> StickPath {
    StickPath::parse("/PIONEER/rekordbox/export.pdb").expect("a valid stick path")
}

/// The path of the My Tags database, `/PIONEER/rekordbox/exportExt.pdb` (ADR-023).
pub fn export_ext_pdb_path() -> StickPath {
    StickPath::parse("/PIONEER/rekordbox/exportExt.pdb").expect("a valid stick path")
}

/// The `PPTH` tag of a track's analysis files (`.DAT` and `.EXT`): the track's audio file
/// path, `file_path`, verbatim, so it equals the track row's file path (slot 20).
///
/// This holds on the real stick: for each of the 826 tracks whose analysis files exist
/// (one track's are missing), `PPTH` in both its `.DAT` and its `.EXT` equals slot 20.
pub fn audio_path_tag(file_path: &ContentPath) -> AudioPath {
    AudioPath::new(file_path.as_stick_path().as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_databases_lie_in_pioneer_rekordbox() {
        assert_eq!(export_pdb_path().as_str(), "/PIONEER/rekordbox/export.pdb");
        assert_eq!(
            export_ext_pdb_path().as_str(),
            "/PIONEER/rekordbox/exportExt.pdb"
        );
    }

    #[test]
    fn the_ppth_tag_holds_the_audio_file_path() {
        let path = ContentPath::for_track("Björk", "Ålbum", "01.mp3");
        assert_eq!(
            audio_path_tag(&path),
            AudioPath::new(path.as_stick_path().as_str())
        );
        assert_eq!(audio_path_tag(&path).path(), "/Contents/Björk/Ålbum/01.mp3");
    }
}
