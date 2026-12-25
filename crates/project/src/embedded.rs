//! Files that are stored inside a schematic or board.

use ecad_sexpr::{Doc, NodeId};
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
    }
}
