use serde_json::{Map, Value, json};
use std::collections::HashMap;

/// What becomes of an entry.
#[derive(Clone, Copy)]
enum Is {
    Text,
    Whole,
    Number,
    Flag,
}
use Is::{Flag, Number, Text, Whole};

/// Entries with the place they have today. If two go to the same place, the first one counts.
const SCHEMATIC: [(&str, &str, Is); 14] = [
    ("PageLayoutDescrFile", "page_layout_descr_file", Text),
    ("PlotDirectoryName", "plot_directory", Text),
    ("NetFmtName", "net_format_name", Text),
    ("SpiceAjustPassiveValues", "spice_adjust_passive_values", Flag),
    ("SubpartIdSeparator", "subpart_id_separator", Whole),
    ("SubpartFirstId", "subpart_first_id", Whole),
    ("LineThickness", "drawing/default_line_thickness", Whole),
    ("WireThickness", "drawing/default_wire_thickness", Whole),
    ("BusThickness", "drawing/default_bus_thickness", Whole),
    ("LabSize", "drawing/default_text_size", Whole),
    ("PinSymbolSize", "drawing/pin_symbol_size", Whole),
    ("JunctionSize", "drawing/default_junction_size", Whole),
    ("FieldNameTemplates", "drawing/field_names", Text),
    ("TextOffsetRatio", "drawing/text_offset_ratio", Number),
];

const BOARD: [(&str, &str, Is); 7] = [
    ("PageLayoutDescrFile", "page_layout_descr_file", Text),
    ("LastNetListRead", "last_paths/netlist", Text),
    ("LastSTEPExportPath", "last_paths/step", Text),
    ("LastIDFExportPath", "last_paths/idf", Text),
    ("LastVRMLExportPath", "last_paths/vrml", Text),
    ("LastSpecctraDSNExportPath", "last_paths/specctra_dsn", Text),
    ("LastGenCADExportPath", "last_paths/gencad", Text),
];

const DESIGN: [(&str, &str, Is); 56] = [
    ("AllowMicroVias", "rules/allow_microvias", Flag),
    ("AllowBlindVias", "rules/allow_blind_buried_vias", Flag),
    ("MinClearance", "rules/min_clearance", Number),
    ("MinTrackWidth", "rules/min_track_width", Number),
    ("MinViaAnnulus", "rules/min_via_annulus", Number),
    ("MinViaDiameter", "rules/min_via_diameter", Number),
    ("MinThroughDrill", "rules/min_through_hole_diameter", Number),
    ("MinViaDrill", "rules/min_through_hole_diameter", Number),
    ("MinMicroViaDiameter", "rules/min_microvia_diameter", Number),
    ("MinMicroViaDrill", "rules/min_microvia_drill", Number),
    ("MinHoleToHole", "rules/min_hole_to_hole", Number),
    ("CopperEdgeClearance", "rules/min_copper_edge_clearance", Number),
    ("SolderMaskClearance", "rules/solder_mask_clearance", Number),
    ("SolderMaskMinWidth", "rules/solder_mask_min_width", Number),
    ("SolderPasteClearance", "rules/solder_paste_clearance", Number),
    ("SolderPasteRatio", "rules/solder_paste_margin_ratio", Number),
    ("SilkLineWidth", "defaults/silk_line_width", Number),
    ("ModuleOutlineThickness", "defaults/silk_line_width", Number),
    ("SilkTextSizeV", "defaults/silk_text_size_v", Number),
    ("ModuleTextSizeV", "defaults/silk_text_size_v", Number),
    ("SilkTextSizeH", "defaults/silk_text_size_h", Number),
    ("ModuleTextSizeH", "defaults/silk_text_size_h", Number),
    ("SilkTextSizeThickness", "defaults/silk_text_thickness", Number),
    ("ModuleTextSizeThickness", "defaults/silk_text_thickness", Number),
    ("SilkTextItalic", "defaults/silk_text_italic", Flag),
    ("SilkTextUpright", "defaults/silk_text_upright", Flag),
    ("CopperLineWidth", "defaults/copper_line_width", Number),
    ("DrawSegmentWidth", "defaults/copper_line_width", Number),
    ("CopperTextSizeV", "defaults/copper_text_size_v", Number),
    ("PcbTextSizeV", "defaults/copper_text_size_v", Number),
    ("CopperTextSizeH", "defaults/copper_text_size_h", Number),
    ("PcbTextSizeH", "defaults/copper_text_size_h", Number),
    ("CopperTextThickness", "defaults/copper_text_thickness", Number),
    ("PcbTextThickness", "defaults/copper_text_thickness", Number),
    ("CopperTextItalic", "defaults/copper_text_italic", Flag),
    ("CopperTextUpright", "defaults/copper_text_upright", Flag),
    ("EdgeCutLineWidth", "defaults/board_outline_line_width", Number),
    ("BoardOutlineThickness", "defaults/board_outline_line_width", Number),
    ("CourtyardLineWidth", "defaults/courtyard_line_width", Number),
    ("FabLineWidth", "defaults/fab_line_width", Number),
    ("FabTextSizeV", "defaults/fab_text_size_v", Number),
    ("FabTextSizeH", "defaults/fab_text_size_h", Number),
    ("FabTextSizeThickness", "defaults/fab_text_thickness", Number),
    ("OthersLineWidth", "defaults/other_line_width", Number),
    ("ModuleOutlineThickness", "defaults/other_line_width", Number),
    ("OthersTextSizeV", "defaults/other_text_size_v", Number),
    ("OthersTextSizeH", "defaults/other_text_size_h", Number),
    ("OthersTextSizeThickness", "defaults/other_text_thickness", Number),
    ("OthersTextItalic", "defaults/other_text_italic", Flag),
    ("OthersTextUpright", "defaults/other_text_upright", Flag),
    ("FabTextItalic", "defaults/fab_text_italic", Flag),
    ("FabTextUpright", "defaults/fab_text_upright", Flag),
    ("DimensionUnits", "defaults/dimension_units", Whole),
    ("DimensionPrecision", "defaults/dimension_precision", Whole),
    ("RequireCourtyardDefinitions", "rule_severities/legacy_no_courtyard_defined", Flag),
    ("ProhibitOverlappingCourtyards", "rule_severities/legacy_courtyards_overlap", Flag),
];

/// The settings in a `.pro` file of KiCad 5 or older, the way `.kicad_pro` files hold them.
pub fn from_old_project(text: &str) -> Value {
    let groups = Groups::read(text);
    let mut schematic = groups.taken("schematic_editor", &SCHEMATIC);
    if let Some(folder) = groups.get("eeschema", "LibDir") {
        schematic["legacy_lib_dir"] = folder.into();
    }
    // Drawn as KiCad 5 did it.
    let drawing = &mut schematic["drawing"];
    if drawing["pin_symbol_size"].is_null() {
        drawing["pin_symbol_size"] = 0.into();
    }
    if drawing["text_offset_ratio"].is_null() {
        drawing["text_offset_ratio"] = 0.08.into();
        drawing["label_size_ratio"] = 0.25.into();
    }
    schematic["legacy_lib_list"] = groups.list("eeschema/libraries", "LibName").collect();

    let mut design = groups.taken("pcbnew", &DESIGN);
    design["zones_allow_external_fillets"] = true.into();
    design["drc_exclusions"] = groups.list("pcbnew", "DRCExclusion").collect();
    let number = |name: String| groups.get("pcbnew", &name).and_then(|v| v.parse::<f64>().ok());
    let numbers = |name: &'static str| {
        let all = (1..).map_while(move |i| Some((i, number(format!("{name}{i}"))?)));
        all.collect::<Vec<(usize, f64)>>()
    };
    let beside = |name: &str, i: usize| number(format!("{name}{i}")).unwrap_or(1.0);
    design["track_widths"] = numbers("TrackWidth").iter().map(|&(_, w)| w).collect();
    let via = |(i, size)| json!({ "diameter": size, "drill": beside("ViaDrill", i) });
    design["via_dimensions"] = numbers("ViaDiameter").into_iter().map(via).collect();
    let pair = |(i, width)| {
        let (gap, via_gap) = (beside("dPairGap", i), beside("dPairViaGap", i));
        json!({ "width": width, "gap": gap, "via_gap": via_gap })
    };
    design["diff_pair_dimensions"] = numbers("dPairWidth").into_iter().map(pair).collect();

    let variables = groups.list("text_variables", "").filter_map(|v| two(&v));
    let variables = variables.map(|(name, value)| (name, Value::from(value)));
    let sheets = groups.list("sheetnames", "").filter_map(|v| two(&v));
    let (symbols, footprints) = ("LibeditFrame", "ModEditFrame");
    json!({
        "board": { "design_settings": design },
        "cvpcb": { "equivalence_files": groups.list("cvpcb/equfiles", "EquName").collect::<Value>() },
        "libraries": {
            "pinned_symbol_libs": groups.list(symbols, "PinnedItems").collect::<Value>(),
            "pinned_footprint_libs": groups.list(footprints, "PinnedItems").collect::<Value>(),
        },
        "pcbnew": groups.taken("pcbnew", &BOARD),
        "schematic": schematic,
        "sheets": sheets.map(|(id, name)| json!([id, name])).collect::<Value>(),
        "text_variables": variables.collect::<Map<String, Value>>(),
    })
}

fn two(text: &str) -> Option<(String, String)> {
    let (a, b) = text.split_once(':').filter(|(_, b)| !b.contains(':'))?;
    Some((a.to_owned(), b.to_owned()))
}

/// The entries of the file by group and name. Neither cares about capitals.
struct Groups(HashMap<(String, String), String>);

impl Groups {
    fn read(text: &str) -> Groups {
        let mut group = String::new();
        let mut all = HashMap::new();
        for line in text.lines().map(str::trim) {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.split(']').next()) {
                group = name.to_ascii_lowercase();
            } else if line.starts_with(['#', ';']) {
            } else if let Some((name, value)) = line.split_once('=') {
                let name = name.trim_end().to_ascii_lowercase();
                all.insert((group.clone(), name), unquoted(value.trim_start()));
            }
        }
        Groups(all)
    }

    fn get(&self, group: &str, name: &str) -> Option<&str> {
        let key = (group.to_ascii_lowercase(), name.to_ascii_lowercase());
        self.0.get(&key).map(String::as_str)
    }

    /// `NAME1`, `NAME2` and so on, up to the first that is missing.
    fn list(&self, group: &'static str, name: &'static str) -> impl Iterator<Item = String> {
        (1..).map_while(move |i| self.get(group, &format!("{name}{i}")).map(str::to_owned))
    }

    fn taken(&self, group: &str, all: &[(&str, &str, Is)]) -> Value {
        let mut json = json!({});
        for (old, new, is) in all {
            let Some(text) = self.get(group, old) else { continue };
            let value: Value = match is {
                Text => text.into(),
                Whole => text.parse::<i64>().map_or(Value::Null, Value::from),
                Number => text.parse::<f64>().map_or(Value::Null, Value::from),
                Flag => text.parse::<i64>().map_or(Value::Null, |v| (v != 0).into()),
            };
            let place = new.split('/').fold(&mut json, |json, key| &mut json[key]);
            if place.is_null() {
                *place = value;
            }
        }
        remove_empty(&mut json);
        json
    }
}

fn remove_empty(json: &mut Value) {
    if let Some(all) = json.as_object_mut() {
        all.values_mut().for_each(remove_empty);
        all.retain(|_, v| !v.is_null());
    }
}

/// Values with blanks at an end are in quotes, and a backslash is before special characters.
fn unquoted(value: &str) -> String {
    let inner = value.strip_prefix('"').map(|v| v.strip_suffix('"').unwrap_or(v));
    let mut text = String::new();
    let mut chars = inner.unwrap_or(value).chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n') => text.push('\n'),
                Some('r') => text.push('\r'),
                Some('t') => text.push('\t'),
                Some(c) => text.push(c),
                None => {}
            },
            c => text.push(c),
        }
    }
    text
}

#[test]
fn reads_settings_of_kicad_5() {
    let json = from_old_project(
        "update=today\n[pcbnew]\nMinViaDrill=0.3\nminTrackWidth=0.2\nTrackWidth1=0.25\nTrackWidth2=0.5\n\
         ViaDiameter1=0.8\nViaDrill1=0.4\nRequireCourtyardDefinitions=0\nPageLayoutDescrFile=a\\\\b.kicad_wks\n\
         [schematic_editor]\nLabSize=60\nSubpartFirstId=65\n[eeschema]\nLibDir=../lib\n\
         [text_variables]\n1=REV:\" x\"\n2=A:b:c\n3=TITLE:Amp\n",
    );
    let design = &json["board"]["design_settings"];
    assert_eq!(
        design["rules"],
        json!({ "min_through_hole_diameter": 0.3, "min_track_width": 0.2 })
    );
    assert_eq!(design["track_widths"], json!([0.25, 0.5]));
    assert_eq!(design["via_dimensions"], json!([{ "diameter": 0.8, "drill": 0.4 }]));
    assert_eq!(design["rule_severities"], json!({ "legacy_no_courtyard_defined": false }));
    assert_eq!(json["pcbnew"]["page_layout_descr_file"], "a\\b.kicad_wks");
    let schematic = &json["schematic"];
    assert_eq!(schematic["legacy_lib_dir"], "../lib");
    assert_eq!(schematic["subpart_first_id"], 65);
    assert_eq!(
        schematic["drawing"],
        json!({ "default_text_size": 60, "pin_symbol_size": 0, "text_offset_ratio": 0.08, "label_size_ratio": 0.25 })
    );
    assert_eq!(json["text_variables"], json!({ "REV": "\" x\"", "TITLE": "Amp" }));
}
