//! Frames through the Kitty graphics protocol, as RGB scaled by the terminal to a cell
//! area.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Pixels per escape sequence: 3072 bytes of RGB become the protocol's limit of 4096
/// base64 characters.
const CHUNK_PIXELS: usize = 1024;

/// Appends the sequence that removes image `id` and frees its memory in the terminal.
pub fn delete(id: u32, out: &mut Vec<u8>) {
    let _ = write!(out, "\x1b_Ga=d,d=I,i={id},q=2\x1b\\");
}

fn base64(bytes: &[u8], out: &mut Vec<u8>) {
    for chunk in bytes.chunks(3) {
        let byte = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
        let n = (byte(0) << 16) | (byte(1) << 8) | byte(2);
        let char_at = |shift: u32| ALPHABET[((n >> shift) & 63) as usize];
        out.push(char_at(18));
        out.push(char_at(12));
        out.push(if chunk.len() > 1 { char_at(6) } else { b'=' });
        out.push(if chunk.len() > 2 { char_at(0) } else { b'=' });
    }
}

/// Appends an RGBA image of `width` by `height` pixels as image `id` (1 or more), scaled
/// by the terminal to `cols` by `rows` cells from the cursor. It replaces the frame before
/// with the same id, and the cursor does not move. The terminal sends no replies.
pub fn encode(
    rgba: &[u8],
    (width, height): (u32, u32),
    (cols, rows): (u16, u16),
    id: u32,
    out: &mut Vec<u8>,
) {
    let mut rgb = [0u8; CHUNK_PIXELS * 3];
    let chunks = rgba.chunks(CHUNK_PIXELS * 4);
    let last = chunks.len().saturating_sub(1);
    for (i, pixels) in chunks.enumerate() {
        let more = u8::from(i < last);
        if i == 0 {
            let _ = write!(
                out,
                "\x1b_Ga=T,f=24,s={width},v={height},c={cols},r={rows},i={id},p=1,q=2,C=1,m={more};"
            );
        } else {
            let _ = write!(out, "\x1b_Gm={more};");
        }
        let n = pixels.len() / 4;
        for (dst, src) in rgb
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(pixels.as_chunks::<4>().0)
        {
            dst.copy_from_slice(&src[..3]);
        }
        base64(&rgb[..n * 3], out);
        out.extend_from_slice(b"\x1b\\");
    }
}

/// Gives each [`FileFrames`] its own file names, so one never removes another's files.
static SENDERS: AtomicU32 = AtomicU32::new(0);

/// Sends frames as temporary files that the terminal reads and then deletes (`t=t`), so
/// the pixels do not pass through the terminal stream. This works only when the terminal
/// runs on the same machine: ask [`FileFrames::query`] first, and use [`encode`] when the
/// terminal does not answer `OK`. Files the terminal did not read are removed on drop.
pub struct FileFrames {
    dir: PathBuf,
    prefix: String,
    next: u64,
    rgb: Vec<u8>,
}

impl Default for FileFrames {
    fn default() -> FileFrames {
        let shm = PathBuf::from("/dev/shm");
        let dir = if shm.is_dir() {
            shm
        } else {
            std::env::temp_dir()
        };
        // A run that the terminal killed (SIGHUP when its window closes) leaves files behind.
        remove_files(&dir, FILE_PREFIX, Some(STALE_FILE_AGE));
        let sender = SENDERS.fetch_add(1, Ordering::Relaxed);
        FileFrames {
            dir,
            prefix: format!("{FILE_PREFIX}{}-{sender}-", std::process::id()),
            next: 0,
            rgb: Vec::new(),
        }
    }
}

impl FileFrames {
    /// Writes a one-pixel file and appends a query for it as image `id`. A terminal that
    /// can read the file answers `ESC _Gi=<id>;OK ESC \`.
    pub fn query(&mut self, id: u32, out: &mut Vec<u8>) -> std::io::Result<()> {
        let path = self.write(&[0, 0, 0])?;
        let _ = write!(out, "\x1b_Gi={id},s=1,v=1,a=q,t=t,f=24;");
        base64(path.as_bytes(), out);
        out.extend_from_slice(b"\x1b\\");
        Ok(())
    }

    /// As [`encode`], but the pixels go through a temporary file.
    pub fn encode(
        &mut self,
        rgba: &[u8],
        (width, height): (u32, u32),
        (cols, rows): (u16, u16),
        id: u32,
        out: &mut Vec<u8>,
    ) -> std::io::Result<()> {
        let mut rgb = std::mem::take(&mut self.rgb);
        rgb.clear();
        rgb.extend(
            rgba.as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2]]),
        );
        let written = self.write(&rgb);
        self.rgb = rgb;
        let path = written?;
        let _ = write!(
            out,
            "\x1b_Ga=T,f=24,t=t,s={width},v={height},c={cols},r={rows},i={id},p=1,q=2,C=1;"
        );
        base64(path.as_bytes(), out);
        out.extend_from_slice(b"\x1b\\");
        Ok(())
    }

    /// Writes `bytes` to the next file and returns its path as text.
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<String> {
        let path = self.dir.join(format!("{}{}.rgb", self.prefix, self.next));
        self.next += 1;
        std::fs::write(&path, bytes)?;
        path.into_os_string()
            .into_string()
            .map_err(|_| std::io::Error::other("temporary path is not UTF-8"))
    }
}

impl Drop for FileFrames {
    fn drop(&mut self) {
        remove_files(&self.dir, &self.prefix, None);
    }
}

/// The start of every frame file name; the terminal reads only files whose name contains
/// `tty-graphics-protocol`.
const FILE_PREFIX: &str = "tty-graphics-protocol-tidewarp-";

/// A frame file this old was never read: a terminal reads each one within milliseconds.
const STALE_FILE_AGE: Duration = Duration::from_secs(10);

/// Removes the files in `dir` whose name starts with `prefix` and, with `older_than`, that
/// were last written longer ago than that.
fn remove_files(dir: &Path, prefix: &str, older_than: Option<Duration>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(prefix) {
            continue;
        }
        let old_enough = older_than.is_none_or(|age| {
            entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|elapsed| elapsed > age)
        });
        if old_enough {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(bytes: &[u8]) -> String {
        let mut out = Vec::new();
        base64(bytes, &mut out);
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn base64_matches_the_rfc_examples() {
        assert_eq!(encoded(b""), "");
        assert_eq!(encoded(b"f"), "Zg==");
        assert_eq!(encoded(b"fo"), "Zm8=");
        assert_eq!(encoded(b"foo"), "Zm9v");
        assert_eq!(encoded(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn a_small_image_is_one_sequence_without_alpha() {
        let mut out = Vec::new();
        encode(&[1, 2, 3, 255, 4, 5, 6, 255], (2, 1), (10, 5), 7, &mut out);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!(
                "\x1b_Ga=T,f=24,s=2,v=1,c=10,r=5,i=7,p=1,q=2,C=1,m=0;{}\x1b\\",
                encoded(&[1, 2, 3, 4, 5, 6])
            )
        );
    }

    /// The file path that a `t=t` sequence names.
    fn sent_path(sequence: &[u8]) -> PathBuf {
        let text = String::from_utf8(sequence.to_vec()).unwrap();
        let payload = text
            .trim_end_matches("\x1b\\")
            .split_once(';')
            .unwrap()
            .1
            .to_string();
        let mut bytes = Vec::new();
        for quad in payload.as_bytes().chunks(4) {
            let value = |c: u8| ALPHABET.iter().position(|&a| a == c).map(|v| v as u32);
            let n = quad
                .iter()
                .fold(0, |n, &c| (n << 6) | value(c).unwrap_or(0));
            let valid = quad.iter().filter(|&&c| c != b'=').count();
            bytes.extend_from_slice(&n.to_be_bytes()[1..valid]);
        }
        PathBuf::from(String::from_utf8(bytes).unwrap())
    }

    #[test]
    fn a_file_frame_writes_rgb_and_names_the_file() {
        let mut frames = FileFrames::default();
        let mut out = Vec::new();
        frames
            .encode(&[1, 2, 3, 255, 4, 5, 6, 255], (2, 1), (10, 5), 7, &mut out)
            .unwrap();
        assert!(out.starts_with(b"\x1b_Ga=T,f=24,t=t,s=2,v=1,c=10,r=5,i=7,p=1,q=2,C=1;"));
        let path = sent_path(&out);
        assert!(path.to_string_lossy().contains("tty-graphics-protocol"));
        assert_eq!(std::fs::read(&path).unwrap(), [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn unread_files_go_when_the_sender_drops() {
        let mut frames = FileFrames::default();
        let mut out = Vec::new();
        frames.query(31, &mut out).unwrap();
        let path = sent_path(&out);
        assert!(path.exists());
        drop(frames);
        assert!(!path.exists());
    }

    #[test]
    fn delete_names_only_its_own_image() {
        let mut out = Vec::new();
        delete(7, &mut out);
        assert_eq!(out, b"\x1b_Ga=d,d=I,i=7,q=2\x1b\\");
    }

    #[test]
    fn a_large_image_is_cut_into_chunks_of_4096_characters() {
        let rgba = vec![7u8; (CHUNK_PIXELS * 2 + 1) * 4];
        let mut out = Vec::new();
        encode(
            &rgba,
            (CHUNK_PIXELS as u32 * 2 + 1, 1),
            (10, 5),
            1,
            &mut out,
        );
        let text = String::from_utf8(out).unwrap();
        let payloads: Vec<&str> = text
            .split("\x1b\\")
            .filter(|s| !s.is_empty())
            .map(|s| s.split_once(';').unwrap().1)
            .collect();
        let lengths: Vec<usize> = payloads.iter().map(|p| p.len()).collect();
        assert_eq!(lengths, [4096, 4096, 4]);
        assert_eq!(text.matches("m=1;").count(), 2);
        assert_eq!(text.matches("m=0;").count(), 1);
    }
}
