//! Barcodes as patterns of dark and light cells.

mod linear;

/// How much of a QR code may be damaged: about 7, 15, 25 or 30 %.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Correction {
    #[default]
    Low,
    Medium,
    Quartile,
    High,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Code39,
    Code128,
    Qr(Correction),
    MicroQr(Correction),
    DataMatrix,
}

/// Cells row by row. Codes made of bars have a single row.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Pattern {
    pub width: usize,
    pub dark: Vec<bool>,
}

/// A dark area in cells. The ends are not part of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Block {
    pub x: (usize, usize),
    pub y: (usize, usize),
}

/// `None` if this kind of barcode cannot hold `text`.
pub fn encode(kind: Kind, text: &str) -> Option<Pattern> {
    if text.is_empty() {
        return None;
    }
    match kind {
        Kind::Code39 => linear::code_39(text),
        Kind::Code128 => linear::code_128(text),
        Kind::Qr(level) => {
            let code = if text.is_ascii() {
                qrcode::QrCode::with_error_correction_level(text, self::level(level)).ok()?
            } else {
                (1..=40).find_map(|v| utf8_qr(text, v, self::level(level)))?
            };
            Some(from_qr(code))
        }
        Kind::MicroQr(level) => {
            let fits = |v| {
                qrcode::QrCode::with_version(text, qrcode::Version::Micro(v), self::level(level))
                    .ok()
            };
            (1..=4).find_map(fits).map(from_qr)
        }
        Kind::DataMatrix => {
            let code = datamatrix::DataMatrix::encode_str(text, datamatrix::SymbolList::default())
                .ok()?
                .bitmap();
            let width = code.width();
            let mut dark = vec![false; width * code.height()];
            code.pixels().for_each(|(x, y)| dark[y * width + x] = true);
            Some(Pattern { width, dark })
        }
    }
}

fn level(c: Correction) -> qrcode::EcLevel {
    match c {
        Correction::Low => qrcode::EcLevel::L,
        Correction::Medium => qrcode::EcLevel::M,
        Correction::Quartile => qrcode::EcLevel::Q,
        Correction::High => qrcode::EcLevel::H,
    }
}

/// A QR code that says that its text is UTF-8, which older scanners do not guess.
fn utf8_qr(text: &str, version: i16, level: qrcode::EcLevel) -> Option<qrcode::QrCode> {
    const UTF_8: u32 = 26;
    let mut bits = qrcode::bits::Bits::new(qrcode::Version::Normal(version));
    bits.push_eci_designator(UTF_8).ok()?;
    bits.push_optimal_data(text.as_bytes()).ok()?;
    bits.push_terminator(level).ok()?;
    qrcode::QrCode::with_bits(bits, level).ok()
}

fn from_qr(code: qrcode::QrCode) -> Pattern {
    let width = code.width();
    Pattern {
        width,
        dark: code
            .into_colors()
            .iter()
            .map(|&c| c == qrcode::Color::Dark)
            .collect(),
    }
}

impl Pattern {
    pub fn height(&self) -> usize {
        self.dark.len() / self.width
    }

    /// Rectangles that together cover the dark cells once.
    pub fn blocks(&self) -> Vec<Block> {
        let mut done: Vec<Block> = Vec::new();
        let mut open: Vec<Block> = Vec::new();
        for (y, row) in self.dark.chunks_exact(self.width).enumerate() {
            let mut now = Vec::new();
            let mut x = 0;
            while x < self.width {
                if !row[x] {
                    x += 1;
                    continue;
                }
                let start = x;
                while x < self.width && row[x] {
                    x += 1;
                }
                // The same run as in the row above makes that block longer.
                let above = open.iter().position(|b| b.x == (start, x));
                let from = above.map_or(y, |i| open.swap_remove(i).y.0);
                now.push(Block {
                    x: (start, x),
                    y: (from, y + 1),
                });
            }
            done.append(&mut open);
            open = now;
        }
        done.append(&mut open);
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_cover_the_dark_cells_once() {
        let p = encode(Kind::Qr(Correction::Low), "THIS IS A TEXT").unwrap();
        assert_eq!((p.width, p.height()), (21, 21));
        let mut seen = vec![0; p.dark.len()];
        for b in p.blocks() {
            for y in b.y.0..b.y.1 {
                (b.x.0..b.x.1).for_each(|x| seen[y * p.width + x] += 1);
            }
        }
        assert!(seen.iter().zip(&p.dark).all(|(&n, &d)| n == d as i32));
    }

    #[test]
    fn a_data_matrix_reads_back() {
        let p = encode(Kind::DataMatrix, "differentcode").unwrap();
        let read = datamatrix::DataMatrix::decode(&p.dark, p.width);
        assert_eq!(read.unwrap(), b"differentcode");
    }

    #[test]
    fn micro_codes_are_small_and_limited() {
        assert_eq!(
            encode(Kind::MicroQr(Correction::Low), "12345")
                .unwrap()
                .width,
            11
        );
        assert_eq!(
            encode(Kind::MicroQr(Correction::Low), &"x".repeat(50)),
            None
        );
    }

    #[test]
    fn other_letters_fit_into_a_qr_code_only() {
        assert!(encode(Kind::Qr(Correction::High), "Größe 5 Ω").is_some());
        assert_eq!(encode(Kind::Code39, "Ω"), None);
        assert_eq!(encode(Kind::Code128, "Ω"), None);
    }
}
