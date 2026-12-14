//! [`StickSource`]: where the reader gets a stick's files (ADR-024).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use crate::export::Export;
use crate::layout::StickPath;

/// Where a [`Stick`](super::Stick) reads the files of a stick: the transport boundary
/// (ADR-024). Only `PIONEER/` files are read through it, never audio.
///
/// Implemented for references and boxes of sources, for a map of paths to bytes (a stick
/// built by hand), for an [`Export`] (a stick built with
/// [`ExportBuilder`](crate::export::ExportBuilder), read back in memory), and for
/// [`DirectorySource`], a mounted stick. Another transport, such as NFS, implements it
/// outside this crate.
pub trait StickSource {
    /// The bytes of the file at `path`; `Ok(None)` when there is no such file.
    ///
    /// # Errors
    ///
    /// The source's error when the file exists but can't be read.
    fn read(&self, path: &StickPath) -> io::Result<Option<Vec<u8>>>;
}

impl<T: StickSource + ?Sized> StickSource for &T {
    fn read(&self, path: &StickPath) -> io::Result<Option<Vec<u8>>> {
        (**self).read(path)
    }
}

impl<T: StickSource + ?Sized> StickSource for Box<T> {
    fn read(&self, path: &StickPath) -> io::Result<Option<Vec<u8>>> {
        (**self).read(path)
    }
}

impl StickSource for BTreeMap<StickPath, Vec<u8>> {
    fn read(&self, path: &StickPath) -> io::Result<Option<Vec<u8>>> {
        Ok(self.get(path).cloned())
    }
}

impl StickSource for Export {
    fn read(&self, path: &StickPath) -> io::Result<Option<Vec<u8>>> {
        Ok(self.file(path).map(<[u8]>::to_vec))
    }
}

/// A stick mounted at a directory, read with `std::fs`.
///
/// Paths are looked up exactly as given, which suits a FAT32 mount; a stick copied to a
/// case-sensitive file system must keep its case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectorySource {
    root: PathBuf,
}

impl DirectorySource {
    /// The stick mounted at `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The directory the stick is mounted at.
    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl StickSource for DirectorySource {
    /// The file at `path` under the root; a file that is not found is `Ok(None)`.
    fn read(&self, path: &StickPath) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(path.under(&self.root)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;
    use crate::export::{ExportBuilder, ExportDate};
    use crate::layout::export_pdb_path;

    fn path(text: &str) -> StickPath {
        StickPath::parse(text).unwrap()
    }

    /// The contract every source keeps: a present file's bytes, and `None` for a missing
    /// one.
    fn contract(source: &dyn StickSource, present: &StickPath, bytes: &[u8]) {
        assert_eq!(source.read(present).unwrap().as_deref(), Some(bytes));
        for absent in ["/PIONEER/absent.dat", "/Contents/no/such/file.aiff"] {
            assert_eq!(source.read(&path(absent)).unwrap(), None, "{absent}");
        }
    }

    #[test]
    fn a_map_keeps_the_contract_also_by_reference_and_boxed() {
        let present = path("/PIONEER/rekordbox/export.pdb");
        let map = BTreeMap::from([(present.clone(), vec![1, 2, 3])]);
        contract(&map, &present, &[1, 2, 3]);
        contract(&&map, &present, &[1, 2, 3]);
        let boxed: Box<dyn StickSource> = Box::new(map.clone());
        contract(&boxed, &present, &[1, 2, 3]);
    }

    #[test]
    fn an_export_keeps_the_contract() {
        let date = ExportDate::new(2026, 12, 14).unwrap();
        let export = ExportBuilder::new(date).build().unwrap();
        let pdb = export.file(&export_pdb_path()).unwrap().to_vec();
        contract(&export, &export_pdb_path(), &pdb);
    }

    /// A unique directory under the system's temporary directory, removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let name = format!(
                "cdj-media-stick-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let dir = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_directory_keeps_the_contract() {
        let dir = TempDir::new();
        let present = path("/PIONEER/rekordbox/export.pdb");
        let file = present.under(&dir.0);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, [4, 5, 6]).unwrap();
        let source = DirectorySource::new(&dir.0);
        assert_eq!(source.root(), dir.0);
        contract(&source, &present, &[4, 5, 6]);
    }

    #[test]
    fn a_directory_reports_other_errors() {
        let dir = TempDir::new();
        // A directory where a file is read is no file, and not "not found".
        std::fs::create_dir_all(dir.0.join("PIONEER")).unwrap();
        let source = DirectorySource::new(&dir.0);
        assert!(source.read(&path("/PIONEER")).is_err());
    }
}
