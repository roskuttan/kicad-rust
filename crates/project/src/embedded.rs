//! Files that are stored inside a schematic or board.

use ecad_sexpr::{Doc, NodeId};
use sha2::{Digest, Sha256};
use std::io::Read;

/// The content of the file `name`. It is packed with Zstandard and written in base 64.
pub fn embedded_file(doc: &Doc, name: &str) -> Option<Vec<u8>> {
    embedded_file_in(doc, doc.root(), name)
}

/// The same for a file that is inside a symbol or footprint.
pub fn embedded_file_in(doc: &Doc, node: NodeId, name: &str) -> Option<Vec<u8>> {
    let all = doc.find(node, "embedded_files")?;
    let named = |f: &_| {
        doc.find(*f, "name").and_then(|n| doc.arg(n, 0)).is_some_and(|n| doc.text(n) == name)
    };
    let file = doc.find_all(all, "file").find(named)?;
    let mut packed = Vec::new();
    for part in doc.args(doc.find(file, "data")?) {
        packed.extend(doc.text(part).bytes());
    }
    let packed = base64(&packed);
    let mut out = Vec::new();
    // No frame or model is larger than this. A damaged file could claim to be.
    let reader = ruzstd::decoding::StreamingDecoder::new(packed.as_slice()).ok()?;
    reader.take(1 << 30).read_to_end(&mut out).ok()?;
    Some(out)
}

/// A model with this check sum, in the board itself or in one of its footprints.
pub fn embedded_model(board: &Doc, name: &str, sum: &str) -> Option<Vec<u8>> {
    let word = |f, what| Some(board.text(board.arg(board.find(f, what)?, 0)?));
    let is_it = |node: &NodeId| {
        board.find(*node, "embedded_files").is_some_and(|all| {
            board.find_all(all, "file").any(|f| {
                word(f, "name").is_some_and(|n| n == name)
                    && word(f, "checksum").unwrap_or_default() == sum
            })
        })
    };
    let root = board.root();
    let node = std::iter::once(root).chain(board.find_all(root, "footprint")).find(is_it)?;
    embedded_file_in(board, node, name)
}

/// A model as a line of `embedded_files`, packed as KiCad does.
pub fn embed_model(name: &str, bytes: &[u8]) -> String {
    let packed =
        ruzstd::encoding::compress_to_vec(bytes, ruzstd::encoding::CompressionLevel::Fastest);
    let packed = with_length(packed, bytes.len());
    let sum: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    let name = name.replace(['"', '\\'], "_");
    let digits = to_base64(&packed);
    let lines: Vec<&str> =
        digits.as_bytes().chunks(76).filter_map(|l| std::str::from_utf8(l).ok()).collect();
    let data = lines.join("\n");
    format!("(file (name \"{name}\") (type model) (data |{data}|) (checksum \"{sum}\"))")
}

/// Writes the length of the content into a frame of Zstandard, which `ruzstd` leaves out. KiCad
/// refuses a file without it.
fn with_length(mut frame: Vec<u8>, length: usize) -> Vec<u8> {
    // Four bytes for the magic number, then what the head has: here only the size of the window.
    let is_short = |head: u8| head & 0b1110_0011 == 0;
    if let (Some(&head), Ok(length)) = (frame.get(4), u32::try_from(length))
        && is_short(head)
    {
        frame[4] = head | 0b1000_0000;
        frame.splice(6..6, length.to_le_bytes());
    }
    frame
}

fn to_base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let all = three.iter().fold(0u32, |all, b| all << 8 | u32::from(*b));
        let all = all << (8 * (3 - three.len()));
        for i in 0..4 {
            let digit = DIGITS[(all >> (18 - 6 * i) & 63) as usize];
            out.push(if i > three.len() { '=' } else { char::from(digit) });
        }
    }
    out
}

/// Skips everything that is not a digit, such as the bars around the data.
pub(crate) fn base64(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for &c in text {
        let digit = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        bits = bits << 6 | digit as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_base_64() {
        assert_eq!(super::base64(b"|SGVs\nbG8=|"), b"Hello");
        for text in ["", "H", "He", "Hel", "Hell"] {
            assert_eq!(
                super::base64(super::to_base64(text.as_bytes()).as_bytes()),
                text.as_bytes()
            );
        }
        assert_eq!(super::to_base64(b"Hello"), "SGVsbG8=");
    }

    #[test]
    fn a_model_in_a_footprint_is_found() {
        let model: Vec<u8> = (0..9999u32).flat_map(|i| (i * i).to_le_bytes()).collect();
        let file = super::embed_model("a.step", &model);
        // `KLUv/` is the magic number, and the next digits say that the length follows.
        assert!(file.contains("(data |KLUv/YQ"), "{}", &file[..80]);
        let text = format!("(kicad_pcb (footprint \"a:b\" (embedded_files {file})))");
        let board = super::Doc::parse(text).unwrap();
        let sum = file.rsplit('"').nth(1).unwrap();
        assert_eq!(super::embedded_model(&board, "a.step", sum), Some(model));
        assert_eq!(super::embedded_model(&board, "a.step", "other"), None);
    }
}
