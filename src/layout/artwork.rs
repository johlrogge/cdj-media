//! [`ArtworkPath`]: where a track's artwork image goes.

use super::StickPath;
use crate::pdb::ArtworkId;

/// The path of an artwork image, derived from its artwork id, as rekordbox lays it out:
/// `/PIONEER/Artwork/{id / 20 + 1:05}/a{id}.jpg`. Directory `00001` holds ids 1 to 19 and
/// each further directory 20 ids: artwork 20 is `/PIONEER/Artwork/00002/a20.jpg`.
///
/// This is rekordbox's scheme: it gives back the path of every artwork row of both local
/// fixtures, the 5 of a fresh export and the 787 of a long-used stick (ids 1 to 835 with
/// gaps, in 42 directories). Neither has an `_m` variant.
///
/// It holds no value: [`for_artwork`](Self::for_artwork) is the path, a plain
/// [`StickPath`], which is what the artwork row holds.
#[derive(Debug)]
pub enum ArtworkPath {}

impl ArtworkPath {
    /// The path of artwork `id`'s image.
    pub fn for_artwork(id: ArtworkId) -> StickPath {
        let id = id.get();
        let path = format!("/PIONEER/Artwork/{:05}/a{id}.jpg", id / 20 + 1);
        StickPath::parse(&path).expect("an artwork path is a valid stick path")
    }

    /// The path of the large (240×240) variant of the image at `path`: `_m` inserted before
    /// the file name's extension, or appended when it has none, as rekordbox names it
    /// (`c1.jpg` and `c1_m.jpg`). `None` when the name would be too long.
    pub fn large(path: &StickPath) -> Option<StickPath> {
        let text = path.as_str();
        let name_at = text.len() - path.file_name().len();
        // A dot that is not the name's first character starts the extension.
        let at = text[name_at..]
            .rfind('.')
            .filter(|&dot| dot > 0)
            .map_or(text.len(), |dot| name_at + dot);
        StickPath::parse(&format!("{}_m{}", &text[..at], &text[at..])).ok()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn path(id: u32) -> String {
        ArtworkPath::for_artwork(ArtworkId::new(id).unwrap()).to_string()
    }

    #[test]
    fn twenty_ids_per_directory_the_first_holding_1_to_19() {
        let cases = [
            (1, "00001/a1.jpg"),
            (19, "00001/a19.jpg"),
            (20, "00002/a20.jpg"),
            (39, "00002/a39.jpg"),
            (40, "00003/a40.jpg"),
            (835, "00042/a835.jpg"),
            (1_999_999, "100000/a1999999.jpg"),
            (u32::MAX, "214748365/a4294967295.jpg"),
        ];
        for (id, rest) in cases {
            assert_eq!(path(id), format!("/PIONEER/Artwork/{rest}"), "{id}");
        }
    }

    fn large(path: &str) -> Option<String> {
        ArtworkPath::large(&StickPath::parse(path).unwrap()).map(|p| p.to_string())
    }

    #[test]
    fn the_large_variant_has_m_before_the_extension() {
        let cases = [
            (
                "/PIONEER/Artwork/00001/c1.jpg",
                "/PIONEER/Artwork/00001/c1_m.jpg",
            ),
            (
                "/PIONEER/Artwork/00002/a20.jpg",
                "/PIONEER/Artwork/00002/a20_m.jpg",
            ),
            (
                "/PIONEER/Artwork/00001/c1.x.png",
                "/PIONEER/Artwork/00001/c1.x_m.png",
            ),
            // No extension, also when only a directory has a dot.
            ("/PIONEER/Art.work/c1", "/PIONEER/Art.work/c1_m"),
            // A leading dot starts no extension.
            ("/PIONEER/.jpg", "/PIONEER/.jpg_m"),
        ];
        for (path, expected) in cases {
            assert_eq!(large(path).as_deref(), Some(expected), "{path}");
        }
        // A 255-unit name, the longest; with `_m` it is too long.
        let long = format!("/{}.jpg", "a".repeat(251));
        assert_eq!(large(&long), None);
    }

    proptest! {
        #[test]
        fn every_id_gives_a_valid_path_that_names_it(id in 1..=u32::MAX) {
            let path = ArtworkPath::for_artwork(ArtworkId::new(id).unwrap());
            prop_assert_eq!(StickPath::parse(path.as_str()), Ok(path.clone()));
            prop_assert_eq!(path.file_name(), format!("a{id}.jpg"));
        }
    }
}
