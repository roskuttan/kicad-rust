//! What a maker sells: the list of order numbers with their packages, as makers publish it. It is
//! a third look at a part that shares nothing with the drawings and tables of the data sheet, and
//! it tells which of several products in a sheet comes in which package.

/// Makers give no more than so many order numbers for a product at once. RL78/G13 has 2,931, of
/// which five are in the list: a package that is missing there can still be sold.
pub const SAMPLE: usize = 5;

/// One line of the list.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Sold {
    /// The product, such as `ISL6560`.
    pub product: String,
    /// What one orders, such as `ISL6560CBZ`.
    pub order: String,
    /// The kind of package, such as `TSSOP`.
    pub kind: String,
    /// The maker's code for the package, such as `PAG48`.
    pub code: String,
    pub pins: u32,
    /// Of the body in millimetres, the longer one first. 0 where the list does not say.
    pub length: f64,
    pub width: f64,
    pub height: f64,
    pub pitch: f64,
    pub is_sold: bool,
    /// Such as `Power Management`.
    pub group: String,
    /// What the product is.
    pub title: String,
    /// The end of the address of the data sheet.
    pub sheet: String,
}

/// Reads lines whose values have tabs between them, in the order of the fields.
pub fn read(text: &str) -> Vec<Sold> {
    let one = |line: &str| {
        let v: Vec<&str> = line.split('\t').collect();
        let number = |i: usize| -> f64 { v.get(i).and_then(|t| t.parse().ok()).unwrap_or(0.0) };
        let text = |i: usize| v.get(i).copied().unwrap_or_default().trim().to_owned();
        let (a, b) = (number(5), number(6));
        Some(Sold {
            product: text(0),
            order: text(1),
            kind: text(2),
            code: text(3),
            pins: v.get(4)?.parse().ok()?,
            length: a.max(b),
            width: a.min(b),
            height: number(7),
            pitch: number(8),
            is_sold: text(9) == "Active",
            group: text(10),
            title: text(11),
            sheet: text(12),
        })
    };
    text.lines().filter_map(one).collect()
}

impl Sold {
    /// Whether this is the product with this name, or one of its order numbers.
    pub fn is_of(&self, name: &str) -> bool {
        let same = |a: &str| a.eq_ignore_ascii_case(name);
        same(&self.product) || same(&self.order) || self.product.split(['/', ',', ' ']).any(same)
    }

    /// What does not fit between the list and the sizes of a body, across and along.
    pub fn differs(&self, body: [f64; 2], pitch: f64) -> Option<String> {
        let (long, short) = (body[0].max(body[1]), body[0].min(body[1]));
        let off = |a: f64, b: f64, room: f64| a > 0.0 && (a - b).abs() > room;
        if off(self.length, long, 0.26) || off(self.width, short, 0.26) {
            return Some(format!(
                "the maker's list says {} x {} mm for {}, not {short} x {long}",
                self.width, self.length, self.order
            ));
        }
        // Lists round 1.27 to 1.3.
        off(self.pitch, pitch, 0.06)
            .then(|| format!("the maker's list says a pitch of {} mm, not {pitch}", self.pitch))
    }
}
