//! Pictures in the files of Capture.

/// A picture as Windows keeps it in memory, with the head that a file of it has. `None` if it is
/// something else.
fn bitmap(data: &[u8]) -> Option<Vec<u8>> {
    let word = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
    let half = |at: usize| Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?));
    let head = word(0)?;
    if !matches!(head, 40 | 108 | 124) || half(12)? != 1 {
        return None;
    }
    let bits = half(14)?;
    let colors = match (word(32)?, bits) {
        (0, 1..=8) => 1 << bits,
        (n, _) => n.min(256),
    };
    // Masks for the colors come after a short head.
    let masks = if word(16)? == 3 && head == 40 { 12 } else { 0 };
    let start = 14 + head + masks + 4 * colors;
    let mut out = b"BM".to_vec();
    out.extend((14 + data.len() as u32).to_le_bytes());
    out.extend([0; 4]);
    out.extend(start.to_le_bytes());
    out.extend(data);
    Some(out)
}

/// The content of a picture as a file.
pub fn file(data: &[u8]) -> Option<Vec<u8>> {
    if let Some(file) = bitmap(data) {
        return Some(file);
    }
    // Documents of other programs have their picture somewhere inside.
    let find = |start: &[u8]| data.windows(start.len()).position(|w| w == start);
    let at = find(b"\x89PNG\r\n\x1a\n").or_else(|| find(b"\xff\xd8\xff"))?;
    Some(data[at..].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitmaps() {
        let mut data = vec![40, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 24, 0];
        data.resize(44, 0);
        let file = file(&data).unwrap();
        assert!(file.starts_with(b"BM"));
        assert_eq!(file[10], 54);
        assert!(ecad_import::picture(&file).is_some());
        assert!(super::file(b"nothing").is_none());
    }
}
