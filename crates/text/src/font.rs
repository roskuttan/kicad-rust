use ecad_geom::Vec2;
use std::sync::OnceLock;

/// One glyph per line, starting at the space. See `LICENSE.newstroke.txt` next to it.
static DATA: &[u8] = include_bytes!("../data/newstroke.txt");

const UNIT: f64 = 1.0 / 21.0;
/// Puts the baseline at 0.
const BASELINE: i32 = 8;

pub struct Font {
    /// Where each glyph starts in [`DATA`], plus the end of the last one.
    starts: Vec<u32>,
    pub space: f64,
}

pub fn get() -> &'static Font {
    static FONT: OnceLock<Font> = OnceLock::new();
    FONT.get_or_init(|| {
        let mut starts = vec![0];
        starts.extend(memchr::memchr_iter(b'\n', DATA).map(|i| i as u32 + 1));
        let mut font = Font { starts, space: 0.0 };
        font.space = font.glyph(' ').width();
        font
    })
}

impl Font {
    /// The glyph for `c`, or a question mark if the font has none.
    pub fn glyph(&self, c: char) -> Glyph {
        let find = |c: char| {
            let i = (c as usize).checked_sub(' ' as usize)?;
            let (start, end) = (*self.starts.get(i)?, *self.starts.get(i + 1)?);
            Some(Glyph {
                code: &DATA[start as usize..end as usize - 1],
            })
        };
        find(c)
            .or_else(|| find('?'))
            .unwrap_or(Glyph { code: b"RR" })
    }
}

#[derive(Clone, Copy)]
pub struct Glyph {
    code: &'static [u8],
}

fn value(b: u8) -> i32 {
    b as i32 - b'R' as i32
}

impl Glyph {
    pub fn width(&self) -> f64 {
        (value(self.code[1]) - value(self.code[0])) as f64 * UNIT
    }

    /// Pen strokes, in letter sizes: a capital is 1 high, from 1/21 below the origin upwards.
    pub fn strokes(self) -> impl Iterator<Item = impl Iterator<Item = Vec2>> {
        let left = value(self.code[0]);
        let (pairs, _) = self.code[2..].as_chunks::<2>();
        pairs.split(|p| p == b" R").map(move |stroke| {
            stroke.iter().map(move |&[x, y]| {
                Vec2::new(
                    (value(x) - left) as f64 * UNIT,
                    (value(y) - BASELINE) as f64 * UNIT,
                )
            })
        })
    }
}
