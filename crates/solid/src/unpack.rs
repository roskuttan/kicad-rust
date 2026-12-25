use crate::Error;
use flate2::read::{DeflateDecoder, GzDecoder};
use std::io::Read;

/// No model is larger than this. A damaged file could claim to be.
const MOST: u64 = 1 << 30;

/// The content of a file packed with gzip or zip, or nothing if it is not packed.
pub fn unpack(bytes: &[u8]) -> Result<Option<Vec<u8>>, Error> {
    let mut out = Vec::new();
    let read = if bytes.starts_with(&[0x1f, 0x8b]) {
        GzDecoder::new(bytes).take(MOST).read_to_end(&mut out)
    } else if bytes.starts_with(b"PK\x03\x04") {
        // The first file in the archive.
        let short = |at: usize| Some(u16::from_le_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]));
        let sizes = short(8).zip(short(26)).zip(short(28));
        let Some(((method, name), extra)) = sizes else { return Err(damaged("a cut off archive")) };
        let data = bytes.get(30 + name as usize + extra as usize..).unwrap_or(&[]);
        match method {
            0 => return Ok(Some(data.to_vec())),
            8 => DeflateDecoder::new(data).take(MOST).read_to_end(&mut out),
            _ => return Err(damaged("an archive packed in a way we do not know")),
        }
    } else {
        return Ok(None);
    };
    read.map_err(|e| damaged(&e.to_string()))?;
    Ok(Some(out))
}

fn damaged(why: &str) -> Error {
    Error::Damaged(why.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::{DeflateEncoder, GzEncoder};
    use std::io::Write;

    #[test]
    fn unpacks_gzip_and_zip() {
        let text = b"ISO-10303-21;".repeat(20);
        assert_eq!(unpack(&text), Ok(None));

        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(&text).unwrap();
        assert_eq!(unpack(&gz.finish().unwrap()), Ok(Some(text.clone())));

        let mut packed = DeflateEncoder::new(Vec::new(), Compression::fast());
        packed.write_all(&text).unwrap();
        let mut zip = b"PK\x03\x04\x14\0\0\0\x08\0".to_vec();
        zip.extend([0; 16]);
        zip.extend([5, 0, 0, 0]);
        zip.extend(b"a.stp");
        zip.extend(packed.finish().unwrap());
        assert_eq!(unpack(&zip), Ok(Some(text)));
        assert!(unpack(b"PK\x03\x04").is_err());
    }
}
