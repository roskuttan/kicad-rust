use crate::Variant;
use crate::{NetClasses, NumberRules};
use serde_json::Value;
use std::borrow::Cow;
use std::io;
use std::path::{Path, PathBuf};

/// What schematics and boards need to know from the `.kicad_pro` file next to them.
#[derive(Debug, Clone)]
pub struct Project {
    pub name: String,
    /// Where it is, if it has been saved.
    pub folder: PathBuf,
    pub variables: Vec<(String, String)>,
    /// `None` if the pages keep the aliases themselves, as before KiCad 10.
    pub bus_aliases: Option<Vec<BusAlias>>,
    /// The pages that are not inside another page, if the project lists them.
    pub top_sheets: Vec<TopSheet>,
    /// What goes between a reference and its unit.
    pub unit_separator: Option<char>,
    /// The name of the first unit: `A`, `a` or `1`.
    pub first_unit: char,
    /// How far curves of a board may be off when they become straight lines, in millimetres.
    pub max_error: Option<f64>,
    /// Width of new lines on a board's fabrication layers, in millimetres.
    pub fab_line_width: Option<f64>,
    pub mask: MaskRules,
    pub drawing: DrawingRules,
    /// The files with the frames around schematic pages and around boards, if not the usual ones.
    pub page_frame: String,
    pub board_frame: String,
    pub classes: NetClasses,
    pub numbers: NumberRules,
    /// The file with the simulations of the schematic. Empty if there is none.
    pub workbook: String,
    /// The versions of the design that differ in their parts. Symbols can name more of them.
    pub variants: Vec<Variant>,
}

/// How solder mask and paste differ from the copper, in millimetres. Boards say this themselves,
/// but early KiCad 6 kept it in the project, which then counts.
#[derive(Debug, Clone, Default)]
pub struct MaskRules {
    pub margin: Option<f64>,
    pub min_width: Option<f64>,
    pub paste_margin: Option<f64>,
    pub paste_ratio: Option<f64>,
}

/// How schematics are drawn. Lengths are in nanometres.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawingRules {
    pub line_width: i32,
    /// Between a wire and the text on it, in letter heights.
    pub text_offset: f64,
    /// Around the text of global labels, in letter heights.
    pub label_margin: f64,
    /// Half the size of the marks at pins. 0 lets the text of the pin decide.
    pub pin_symbol: i32,
    /// Diameter of junctions, in widths of the default wire.
    pub junction: f64,
    /// Radius of the bows where wires cross, in line widths. 0 draws none.
    pub hop: f64,
    /// Lengths of dashes and gaps, in line widths.
    pub dash: f64,
    pub gap: f64,
    /// Whether parts that are not fitted are crossed out.
    pub dnp_marks: bool,
    pub sheet_refs: SheetRefs,
}

/// The list of other pages that a global label can show.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetRefs {
    pub shown: bool,
    /// Whether the label's own page is in the list.
    pub own_page: bool,
    /// `1..5` instead of `1,2,5`.
    pub short: bool,
    pub prefix: String,
    pub suffix: String,
}

const MIL: f64 = 25_400.0;

impl Default for DrawingRules {
    fn default() -> DrawingRules {
        DrawingRules {
            line_width: 152_400,
            text_offset: 0.15,
            label_margin: 0.375,
            pin_symbol: 635_000,
            junction: 6.0,
            hop: 0.0,
            dash: 12.0,
            gap: 3.0,
            dnp_marks: true,
            sheet_refs: SheetRefs {
                shown: false,
                own_page: true,
                short: false,
                prefix: "[".to_owned(),
                suffix: "]".to_owned(),
            },
        }
    }
}

impl DrawingRules {
    fn take(&mut self, json: &Value) {
        const DOTS: [f64; 6] = [0.0, 1.7, 4.0, 6.0, 9.0, 12.0];
        let number = |name: &str| json[name].as_f64();
        let mils = |name: &str, low: f64| {
            number(name).filter(|v| (low..=1000.0).contains(v)).map(|v| (v * MIL).round() as i32)
        };
        let ratio = |name: &str| number(name).filter(|v| (0.0..=2.0).contains(v));
        let choice = |name: &str| DOTS.get(json[name].as_u64()? as usize).copied();
        let d = DrawingRules::default();
        let yes = |name: &str, usual| json[name].as_bool().unwrap_or(usual);
        let text = |name: &str, usual| json[name].as_str().map_or(usual, str::to_owned);
        *self = DrawingRules {
            line_width: mils("default_line_thickness", 5.0).unwrap_or(d.line_width),
            text_offset: ratio("text_offset_ratio").unwrap_or(d.text_offset),
            label_margin: ratio("label_size_ratio").unwrap_or(d.label_margin),
            pin_symbol: mils("pin_symbol_size", 0.0).unwrap_or(d.pin_symbol),
            junction: choice("junction_size_choice").unwrap_or(d.junction),
            hop: choice("hop_over_size_choice").unwrap_or(d.hop),
            dash: number("dashed_lines_dash_length_ratio").unwrap_or(d.dash),
            gap: number("dashed_lines_gap_length_ratio").unwrap_or(d.gap),
            dnp_marks: yes("show_dnp_markers", d.dnp_marks),
            sheet_refs: SheetRefs {
                shown: yes("intersheets_ref_show", d.sheet_refs.shown),
                own_page: yes("intersheets_ref_own_page", d.sheet_refs.own_page),
                short: yes("intersheets_ref_short", d.sheet_refs.short),
                prefix: text("intersheets_ref_prefix", d.sheet_refs.prefix),
                suffix: text("intersheets_ref_suffix", d.sheet_refs.suffix),
            },
        };
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusAlias {
    pub name: String,
    pub members: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct TopSheet {
    pub file: String,
    pub name: String,
    pub uuid: String,
}

impl Project {
    pub fn empty(name: &str) -> Project {
        Project {
            name: name.to_owned(),
            folder: PathBuf::new(),
            variables: Vec::new(),
            bus_aliases: None,
            top_sheets: Vec::new(),
            unit_separator: None,
            first_unit: 'A',
            max_error: None,
            fab_line_width: None,
            mask: MaskRules::default(),
            drawing: DrawingRules::default(),
            page_frame: String::new(),
            board_frame: String::new(),
            classes: NetClasses::default(),
            numbers: NumberRules::default(),
            workbook: String::new(),
            variants: Vec::new(),
        }
    }

    /// Reads the content of a `.kicad_pro` file. `None` if it is broken.
    pub fn parse(name: &str, content: &[u8]) -> Option<Project> {
        let mut project = Project::empty(name);
        project.take(&serde_json::from_slice(content).ok()?);
        Some(project)
    }

    /// Reads the project of a schematic or board. Without one, or if it is broken, defaults apply.
    pub fn beside(page: &Path) -> Project {
        let name = page.file_stem().unwrap_or_default().to_string_lossy();
        let mut project = Project::empty(&name);
        project.folder = page.parent().unwrap_or(Path::new("")).to_owned();
        if let Some(json) = settings_beside(page) {
            project.take(&json);
        }
        project
    }

    /// Writes the variants to the project file beside `page`, and leaves everything else in it.
    pub fn save_variants(&self, page: &Path) -> io::Result<()> {
        change_file(page, |json| {
            let one = |v: &Variant| match v.description.is_empty() {
                true => serde_json::json!({ "name": v.name }),
                false => serde_json::json!({ "name": v.name, "description": v.description }),
            };
            let mut all = self.variants.clone();
            all.sort_by(|a, b| a.name.cmp(&b.name));
            json["schematic"]["variants"] = all.iter().map(one).collect();
        })
    }

    /// The value of a text variable that belongs to the project.
    pub fn variable(&self, name: &str) -> Option<Cow<'_, str>> {
        if name == "PROJECTNAME" {
            return Some(Cow::Borrowed(&self.name));
        }
        if let Some(value) = crate::now::variable(name, &self.folder) {
            return Some(Cow::Owned(value));
        }
        self.variables.iter().find(|(k, _)| k == name).map(|(_, v)| Cow::Borrowed(v.as_str()))
    }

    fn take(&mut self, json: &Value) {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        if let Some(all) = json["text_variables"].as_object() {
            self.variables = all.iter().map(|(k, v)| (k.clone(), text(v))).collect();
        }
        let sch = &json["schematic"];
        if let Some(all) = sch["bus_aliases"].as_object() {
            let members = |v: &Value| v.as_array().into_iter().flatten().map(text).collect();
            let alias =
                |(k, v): (&String, &Value)| BusAlias { name: k.clone(), members: members(v) };
            self.bus_aliases = Some(all.iter().map(alias).collect());
        }
        self.page_frame = text(&sch["page_layout_descr_file"]);
        self.board_frame = text(&json["pcbnew"]["page_layout_descr_file"]);
        self.workbook = text(&sch["ngspice"]["workbook_filename"]);
        self.drawing.take(&sch["drawing"]);
        self.numbers = NumberRules::read(sch);
        // KiCad 6 had one value for both.
        let ratio = sch["drawing"]["text_offset_ratio"].as_f64();
        if let (Some(0), Some(ratio)) = (sch["meta"]["version"].as_i64(), ratio) {
            self.drawing.label_margin = ratio;
        }
        self.classes = NetClasses::read(&json["net_settings"]);
        for v in sch["variants"].as_array().into_iter().flatten() {
            let variant = Variant { name: text(&v["name"]), description: text(&v["description"]) };
            if !variant.name.is_empty() && !self.variants.iter().any(|v| v.name == variant.name) {
                self.variants.push(variant);
            }
        }
        for s in sch["top_level_sheets"].as_array().into_iter().flatten() {
            self.top_sheets.push(TopSheet {
                file: text(&s["filename"]),
                name: text(&s["name"]),
                uuid: text(&s["uuid"]),
            });
        }
        let character = |v: &Value| v.as_u64().and_then(|v| char::from_u32(v as u32));
        self.unit_separator = character(&sch["subpart_id_separator"]).filter(|&c| c != '\0');
        self.first_unit = character(&sch["subpart_first_id"]).unwrap_or('A');
        let board = &json["board"]["design_settings"];
        self.max_error = board["rules"]["max_error"].as_f64();
        self.fab_line_width = board["defaults"]["fab_line_width"].as_f64();
        if board["meta"]["version"].as_u64().is_some_and(|v| v < 2) {
            let rule = |name| board["rules"][name].as_f64();
            self.mask = MaskRules {
                margin: rule("solder_mask_clearance"),
                min_width: rule("solder_mask_min_width"),
                paste_margin: rule("solder_paste_clearance"),
                paste_ratio: rule("solder_paste_margin_ratio"),
            };
        }
    }

    /// The name of a unit as it appears behind a reference: `B` in `U1B`.
    pub fn unit_name(&self, unit: u32) -> String {
        if self.first_unit.is_ascii_digit() {
            return unit.to_string();
        }
        let mut n = unit;
        let mut letters = Vec::new();
        while n > 0 {
            let u = (n - 1) % 26;
            letters.push((self.first_unit as u8 + u as u8) as char);
            n = (n - u) / 26;
        }
        letters.iter().rev().collect()
    }
}

/// The content of the project file beside a schematic or board: `.kicad_pro`, or else `.pro` of
/// KiCad 5 and older.
pub fn settings_beside(page: &Path) -> Option<Value> {
    let new = std::fs::read(page.with_extension("kicad_pro")).ok();
    new.and_then(|text| serde_json::from_slice(&text).ok()).or_else(|| old_beside(page))
}

fn old_beside(page: &Path) -> Option<Value> {
    let old = std::fs::read(page.with_extension("pro")).ok()?;
    Some(crate::from_old_project(&String::from_utf8_lossy(&old)))
}

/// What a `.kicad_pro` file needs to say to replace the `.pro` file beside a schematic or board.
pub fn new_beside(page: &Path) -> Option<Value> {
    let mut json = old_beside(page)?;
    json["meta"] = meta(page);
    Some(json)
}

fn meta(page: &Path) -> Value {
    let file = page.with_extension("kicad_pro");
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    serde_json::json!({ "filename": name, "version": 3 })
}

/// Changes the `.kicad_pro` file beside a schematic or board, or makes one if there is none, with
/// the settings of the `.pro` file if there is one. What `f` does not touch stays.
pub fn change_file(page: &Path, f: impl FnOnce(&mut Value)) -> io::Result<()> {
    let file = page.with_extension("kicad_pro");
    let mut json: Value = match std::fs::read(&file) {
        Ok(text) => serde_json::from_slice(&text)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            new_beside(page).unwrap_or_else(|| serde_json::json!({ "meta": meta(page) }))
        }
        Err(e) => return Err(e),
    };
    f(&mut json);
    // Never leaves half a file behind.
    let beside = file.with_extension("kicad_pro.new");
    std::fs::write(&beside, format!("{json:#}\n"))?;
    std::fs::rename(beside, file)
}
