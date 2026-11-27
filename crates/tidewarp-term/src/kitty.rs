//! Frames through the Kitty graphics protocol, as RGB scaled by the terminal to a cell
//! area.

use std::io::Write;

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
