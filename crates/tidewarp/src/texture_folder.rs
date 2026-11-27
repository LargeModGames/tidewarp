//! Disk textures from folders: the image files found by file stem, read and decoded when a
//! preset needs them.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use crate::engine::{Engine, Error, PresetId};
use crate::textures::TextureImage;

/// Texture files are a few megabytes at most; a larger file is not read.
const MAX_FILE_BYTES: u64 = 64 << 20;

const EXTENSIONS: [&str; 5] = ["jpg", "jpeg", "jfif", "png", "tga"];

/// The JPEG, PNG and TGA files under some folders, by lowercase file stem.
///
/// Subfolders are searched too, except those whose name starts with `_`, where preset
/// packs keep broken or unfinished files. On a name clash the first folder wins, then the
/// first path in sorted order.
///
/// ```no_run
/// # fn run(engine: &mut tidewarp::Engine, text: &str) -> Result<(), tidewarp::Error> {
/// use tidewarp::{TextureFolder, Transition};
///
/// let textures = TextureFolder::scan(["presets", "textures"]);
/// engine.set_texture_names(textures.names());
/// let id = engine.load_preset(text)?;
/// let added = textures.add_needed(engine, id);
/// engine.switch_to(id, Transition::Blend(3.0))?;
/// // The running preset keeps its textures; free the engine's copies.
/// for name in &added {
///     engine.remove_texture(name);
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Default)]
#[cfg_attr(docsrs, doc(cfg(feature = "textures")))]
pub struct TextureFolder {
    files: BTreeMap<String, PathBuf>,
}

impl TextureFolder {
    /// Finds the image files under `folders`. Folders that cannot be read are skipped.
    pub fn scan<P: AsRef<Path>>(folders: impl IntoIterator<Item = P>) -> TextureFolder {
        let mut files = BTreeMap::new();
        for folder in folders {
            let mut paths = Vec::new();
            collect(folder.as_ref(), &mut HashSet::new(), &mut paths);
            paths.sort();
            for path in paths {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    files.entry(stem.to_lowercase()).or_insert(path);
                }
            }
        }
        TextureFolder { files }
    }

    /// The texture names, for [`Engine::set_texture_names`].
    pub fn names(&self) -> Vec<String> {
        self.files.keys().cloned().collect()
    }

    /// How many images there are.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// True when no image was found.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Reads and decodes the image for `name`, compared without case.
    pub fn image(&self, name: &str) -> Result<TextureImage, Error> {
        let path = self
            .files
            .get(&name.to_lowercase())
            .ok_or_else(|| Error::Texture(format!("no image named {name}")))?;
        let failed = |e: std::io::Error| Error::Texture(format!("{}: {e}", path.display()));
        if std::fs::metadata(path).map_err(failed)?.len() > MAX_FILE_BYTES {
            return Err(Error::Texture(format!(
                "{} is larger than {MAX_FILE_BYTES} bytes",
                path.display()
            )));
        }
        TextureImage::decode(&std::fs::read(path).map_err(failed)?)
    }

    /// Adds the textures that preset `id` needs and this folder has, before
    /// [`Engine::switch_to`]. Returns the names it added; a missing or broken image is
    /// left out and samples mid-grey.
    pub fn add_needed(&self, engine: &mut Engine, id: PresetId) -> Vec<String> {
        let mut added = Vec::new();
        for name in engine.textures_needed(id) {
            if let Ok(image) = self.image(&name)
                && engine.add_texture(&name, image).is_ok()
            {
                added.push(name);
            }
        }
        added
    }
}

/// The image files under `dir`. Each directory is visited once, so symlink loops end.
fn collect(dir: &Path, visited: &mut HashSet<PathBuf>, out: &mut Vec<PathBuf>) {
    let Ok(real) = dir.canonicalize() else {
        return;
    };
    if !visited.insert(real) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if !entry.file_name().to_string_lossy().starts_with('_') {
                collect(&path, visited, out);
            }
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
        {
            out.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Scratch {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "tidewarp-folder-{name}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    /// A 1x1 red TGA.
    const RED_TGA: [u8; 22] = [
        0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 32, 8, 0, 0, 255, 255,
    ];

    #[test]
    fn images_are_found_by_lowercase_stem_and_the_first_folder_wins() {
        let (a, b) = (scratch("a"), scratch("b"));
        std::fs::create_dir_all(a.0.join("sub")).unwrap();
        std::fs::write(a.0.join("sub").join("Clouds.TGA"), RED_TGA).unwrap();
        std::fs::write(b.0.join("clouds.jpg"), b"not an image").unwrap();
        std::fs::write(b.0.join("notes.txt"), b"text").unwrap();
        let folder = TextureFolder::scan([&a.0, &b.0]);
        assert_eq!(folder.names(), ["clouds"]);
        let image = folder.image("CLOUDS").unwrap();
        assert_eq!((image.width, image.height), (1, 1));
    }

    #[test]
    fn a_missing_or_broken_image_is_an_error() {
        let a = scratch("broken");
        std::fs::write(a.0.join("worms.png"), b"not an image").unwrap();
        let folder = TextureFolder::scan([&a.0]);
        assert!(matches!(folder.image("worms"), Err(Error::Texture(_))));
        assert!(matches!(folder.image("clouds"), Err(Error::Texture(_))));
    }

    #[test]
    fn folders_starting_with_an_underscore_are_skipped() {
        let a = scratch("underscore");
        std::fs::create_dir_all(a.0.join("_broken_maybe")).unwrap();
        std::fs::write(a.0.join("_broken_maybe").join("sky.tga"), RED_TGA).unwrap();
        assert!(TextureFolder::scan([&a.0]).is_empty());
    }
}
