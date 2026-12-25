//! Lines of the files. Version 2 has lists of values, version 3 has names for them. Here all of
//! them have the names of version 3.

use ecad_geom::{HAlign, VAlign};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::HashMap;

/// One thing in a drawing, or one that is said about it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub kind: String,
    pub id: String,
    pub values: Map<String, Value>,
}

impl Row {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.values.get(name).filter(|v| !v.is_null())
    }

    /// A value as a text, without spaces around it. Empty if there is none.
    pub fn text(&self, name: &str) -> Cow<'_, str> {
        self.get(name).map_or(Cow::Borrowed(""), text)
    }

    pub fn number(&self, name: &str) -> Option<f64> {
        self.get(name).and_then(number)
    }

    pub fn yes(&self, name: &str) -> bool {
        self.get(name).is_some_and(yes)
    }

    /// A whole number, such as that of a layer.
    pub fn count(&self, name: &str) -> Option<i64> {
        self.number(name).map(|v| v as i64)
    }

    pub fn list(&self, name: &str) -> &[Value] {
        self.get(name).and_then(Value::as_array).map_or(&[], Vec::as_slice)
    }

    /// How a text on a sheet is held.
    pub fn align(&self) -> (HAlign, VAlign) {
        let word = self.text("align");
        let (h, v) = word.split_once('_').unwrap_or_default();
        let h = match (h, self.count("hAlign")) {
            ("CENTER" | "MIDDLE", _) | (_, Some(1)) => HAlign::Center,
            ("RIGHT", _) | (_, Some(2)) => HAlign::Right,
            _ => HAlign::Left,
        };
        let v = match (v, self.count("vAlign")) {
            ("TOP", _) | (_, Some(0)) => VAlign::Top,
            ("CENTER" | "MIDDLE", _) | (_, Some(1)) => VAlign::Center,
            _ => VAlign::Bottom,
        };
        (h, v)
    }

    /// How a text on a board is held.
    pub fn origin(&self) -> (HAlign, VAlign) {
        let word = self.text("origin");
        if let Some((h, v)) = word.split_once('_') {
            let h = match h {
                "CENTER" | "MIDDLE" => HAlign::Center,
                "RIGHT" => HAlign::Right,
                _ => HAlign::Left,
            };
            let v = match v {
                "TOP" => VAlign::Top,
                "CENTER" | "MIDDLE" => VAlign::Center,
                _ => VAlign::Bottom,
            };
            return (h, v);
        }
        let n = self.count("origin").filter(|n| (1..=9).contains(n)).unwrap_or(3) as usize - 1;
        let h = [HAlign::Left, HAlign::Center, HAlign::Right][n / 3];
        let v = [VAlign::Top, VAlign::Center, VAlign::Bottom][n % 3];
        (h, v)
    }
}

pub fn text(v: &Value) -> Cow<'_, str> {
    match v {
        Value::String(s) => Cow::Borrowed(s.trim()),
        Value::Number(n) => Cow::Owned(n.to_string()),
        Value::Bool(b) => Cow::Borrowed(if *b { "yes" } else { "no" }),
        _ => Cow::Borrowed(""),
    }
}

pub fn number(v: &Value) -> Option<f64> {
    let n = match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    };
    n.filter(|n| n.is_finite())
}

pub fn yes(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => matches!(s.trim(), "1" | "yes" | "Yes" | "true"),
        _ => false,
    }
}

/// The names of the values after the kind, for lines of sheets and symbols in version 2. An empty
/// name leaves a value out.
pub(super) fn sheet_names(kind: &str) -> &'static [&'static str] {
    match kind {
        "COMPONENT" => &["id", "partId", "x", "y", "rotation", "isMirror", "attrs"],
        "ATTR" => &[
            "id",
            "parentId",
            "key",
            "value",
            "keyVisible",
            "valueVisible",
            "x",
            "y",
            "rotation",
            "font",
        ],
        "WIRE" => &["id", "lines", "line"],
        "BUS" => &["id", "lines", "line"],
        "PIN" => &["id", "display", "", "x", "y", "length", "rotation", "color", "pinShape"],
        "PART" => &["id", "box"],
        "RECT" => &["id", "dotX1", "dotY1", "dotX2", "dotY2", "radiusX", "radiusY", "", "line"],
        "CIRCLE" => &["id", "centerX", "centerY", "radius", "line"],
        "ELLIPSE" => &["id", "centerX", "centerY", "radiusX", "radiusY", "rotation", "line"],
        "ARC" => &["id", "startX", "startY", "referX", "referY", "endX", "endY", "line"],
        "BEZIER" => &["id", "controls", "line"],
        "POLY" => &["id", "points", "closed", "line"],
        "TEXT" => &["id", "x", "y", "rotation", "value", "font"],
        "OBJ" => &[
            "id", "fileName", "startX", "startY", "width", "height", "rotation", "isMirror",
            "content",
        ],
        "FONTSTYLE" => &[
            "id",
            "",
            "color",
            "fontFamily",
            "fontSize",
            "italic",
            "fontWeight",
            "underline",
            "strikeout",
            "vAlign",
            "hAlign",
        ],
        "LINESTYLE" => &["id", "strokeColor", "strokeStyle", "fillColor", "strokeWidth"],
        _ => &["id"],
    }
}

/// The same for boards and footprints.
pub(super) fn board_names(kind: &str) -> &'static [&'static str] {
    match kind {
        "LAYER" => &["layerId", "layerType", "layerName", "flags"],
        "NET" => &[
            "name",
            "netType",
            "specialColor",
            "retLine",
            "differentialName",
            "isPositiveNet",
            "equalLengthGroupName",
        ],
        "RULE" => &["ruleType", "name", "default", "context"],
        "RULE_SELECTOR" => &["selector", "ruleOrder", "rules"],
        "LAYER_PHYS" => {
            &["layerId", "material", "thickness", "permittivity", "lossTangent", "isKeepIsland"]
        }
        "PAD_NET" => &["component", "num", "padNet", "padId"],
        "CANVAS" => &["originX", "originY", "unit"],
        "VIA" => &[
            "id",
            "",
            "netName",
            "ruleName",
            "centerX",
            "centerY",
            "holeDiameter",
            "viaDiameter",
            "viaType",
            "topSolderExpansion",
            "bottomSolderExpansion",
            "locked",
        ],
        "LINE" => {
            &["id", "", "netName", "layerId", "startX", "startY", "endX", "endY", "width", "locked"]
        }
        "ARC" => &[
            "id", "", "netName", "layerId", "startX", "startY", "endX", "endY", "angle", "width",
            "locked",
        ],
        "POLY" => &["id", "", "netName", "layerId", "width", "path", "locked"],
        "FILL" => &["id", "", "netName", "layerId", "width", "fillStyle", "path", "locked"],
        "POUR" => &[
            "id",
            "",
            "netName",
            "layerId",
            "width",
            "name",
            "order",
            "path",
            "pourType",
            "keepIsland",
            "locked",
        ],
        "POURED" => &["id", "pourId", "strokeWidth", "fill", "path"],
        "TEARDROP" => &["id", "netName", "layerId", "path"],
        "REGION" => &["id", "", "layerId", "width", "prohibitType", "path", "locked"],
        "PAD" => &[
            "id",
            "",
            "netName",
            "layerId",
            "num",
            "centerX",
            "centerY",
            "padAngle",
            "hole",
            "defaultPad",
            "specialPad",
            "padOffsetX",
            "padOffsetY",
            "relativeAngle",
            "plated",
            "padType",
            "topSolderExpansion",
            "bottomSolderExpansion",
            "topPasteExpansion",
            "bottomPasteExpansion",
            "locked",
            "connectMode",
            "spokeSpace",
            "spokeWidth",
            "spokeAngle",
        ],
        "COMPONENT" => &["id", "", "layerId", "x", "y", "angle", "attrs", "locked"],
        "ATTR" => &[
            "id",
            "",
            "parentId",
            "layerId",
            "x",
            "y",
            "key",
            "value",
            "keyVisible",
            "valueVisible",
            "fontFamily",
            "fontSize",
            "strokeWidth",
            "bold",
            "italic",
            "origin",
            "angle",
            "reverse",
            "expansion",
            "mirror",
            "locked",
        ],
        "STRING" => &[
            "id",
            "",
            "layerId",
            "x",
            "y",
            "text",
            "fontFamily",
            "fontSize",
            "strokeWidth",
            "bold",
            "italic",
            "origin",
            "angle",
            "reverse",
            "expansion",
            "mirror",
            "locked",
        ],
        "IMAGE" => {
            &["id", "", "layerId", "startX", "startY", "width", "height", "angle", "mirror", "path"]
        }
        "OBJ" => &[
            "id", "", "layerId", "fileName", "startX", "startY", "width", "height", "angle",
            "mirror", "content",
        ],
        "DIMENSION" => &[
            "id",
            "dimensionType",
            "layerId",
            "unit",
            "strokeWidth",
            "precision",
            "",
            "points",
            "locked",
        ],
        "BLOB" => &["id", "fileName", "content"],
        _ => &["id"],
    }
}

/// The names of what stands together in the ids of version 3.
pub(super) fn id_names(kind: &str) -> &'static [&'static str] {
    match kind {
        "LAYER" | "LAYER_PHYS" => &["layerId"],
        "NET" => &["name"],
        "RULE" => &["ruleType", "name"],
        "RULE_SELECTOR" => &["selector"],
        "POURED" => &["pourId"],
        "PAD_NET" => &["component", "num", "padId"],
        _ => &[],
    }
}

/// Reads a line of version 2. The first one of a document says what it is.
pub fn from_list(line: &str, board: bool) -> Option<Row> {
    let Ok(Value::Array(all)) = serde_json::from_str(line) else { return None };
    let mut all = all.into_iter();
    let kind = text(&all.next()?).into_owned();
    // Older files have the picture itself in the line.
    let has_data = |v: &Value| v.as_str().is_some_and(|s| s.contains(";base64"));
    let names: &[&str] = match kind.as_str() {
        "OBJ" if !board && all.as_slice().get(2).is_some_and(has_data) => {
            &["id", "", "type", "startX", "startY", "width", "height", "rotation", "content"]
        }
        // Older files have one area each, and only the name of the file says which.
        "POURED" if all.len() == 4 => &["id", "strokeWidth", "fill", "path"],
        // The letters of one text, or of all that say the same with the same font.
        "FONT" if all.len() == 4 => &["id", "width", "height", "path"],
        "FONT" => &[
            "text",
            "fontFamily",
            "fontSize",
            "strokeWidth",
            "bold",
            "italic",
            "",
            "",
            "width",
            "height",
            "path",
        ],
        kind if board => board_names(kind),
        kind => sheet_names(kind),
    };
    let named = names.iter().zip(all).filter(|(n, v)| !n.is_empty() && !v.is_null());
    let mut values: Map<String, Value> = named.map(|(n, v)| ((*n).to_owned(), v)).collect();
    let id = values.remove("id").map(|v| text(&v).into_owned()).unwrap_or_default();
    Some(Row { kind, id, values })
}

/// A line of version 3.
pub struct Pair {
    pub row: Row,
    /// The line with the higher number counts, if there are several with the same id.
    pub ticket: i64,
    /// It is not deleted.
    pub live: bool,
}

/// Reads a line of version 3: what it says about itself, and its values.
pub fn from_pair(line: &str) -> Option<Pair> {
    let (head, values) = line.split_once("||")?;
    let Ok(Value::Object(head)) = serde_json::from_str(head) else { return None };
    let values = values.trim().trim_end_matches('|');
    let values = match serde_json::from_str(values) {
        Ok(Value::Object(values)) => Some(values),
        _ => None,
    };
    let live = values.is_some();
    let mut values = values.unwrap_or_default();
    let kind = text(head.get("type")?).into_owned();
    let id = head.get("id").map(|v| text(v).into_owned()).unwrap_or_default();
    let ticket = head.get("ticket").and_then(number).unwrap_or(0.0) as i64;
    let names = id_names(&kind);
    if !names.is_empty()
        && let Ok(Value::Array(all)) = serde_json::from_str(&id)
    {
        for (name, v) in names.iter().zip(all.into_iter().skip(1)) {
            values.entry((*name).to_owned()).or_insert(v);
        }
    }
    Some(Pair { row: Row { kind, id, values }, ticket, live })
}

/// Puts the styles of lines and texts into what has them.
pub fn put_styles(rows: &mut Vec<Row>) {
    let mut styles: HashMap<String, Map<String, Value>> = HashMap::new();
    rows.retain_mut(|r| {
        let is_style = matches!(r.kind.as_str(), "FONTSTYLE" | "LINESTYLE");
        if is_style {
            styles.insert(std::mem::take(&mut r.id), std::mem::take(&mut r.values));
        }
        !is_style
    });
    for r in rows {
        for by in ["font", "line"] {
            let Some(style) = r.values.remove(by) else { continue };
            for (name, v) in styles.get(text(&style).as_ref()).into_iter().flatten() {
                r.values.entry(name.clone()).or_insert_with(|| v.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_versions_are_alike() {
        let old = r#"["PAD_NET","e0","B7","USB_N","e8"]"#;
        let new = r#"{"type":"PAD_NET","ticket":7,"id":"[\"PAD_NET\",\"e0\",\"B7\",\"e8\"]"}||{"padNet":"USB_N"}|"#;
        let old = from_list(old, true).unwrap();
        let new = from_pair(new).unwrap();
        assert_eq!((&old.values, new.ticket, new.live), (&new.row.values, 7, true));
        assert_eq!(
            (old.text("num"), old.text("padNet"), old.text("x")),
            ("B7".into(), "USB_N".into(), "".into())
        );
    }

    #[test]
    fn styles() {
        let lines = [
            r#"["TEXT","e1",1,2.5,90,"Hello","st1",0]"#,
            r##"["FONTSTYLE","st1",null,"#FF0000",null,"20",1,null,null,null,1,2]"##,
        ];
        let mut rows: Vec<Row> = lines.iter().filter_map(|l| from_list(l, false)).collect();
        put_styles(&mut rows);
        let r = &rows[0];
        assert_eq!((rows.len(), r.number("fontSize"), r.yes("italic")), (1, Some(20.0), true));
        assert_eq!((r.align(), r.number("y")), ((HAlign::Right, VAlign::Center), Some(2.5)));
        let new = from_pair(r#"{"type":"TEXT","id":"e1"}||{"align":"RIGHT_MIDDLE"}|"#).unwrap();
        assert_eq!(new.row.align(), r.align());
        assert!(!from_pair(r#"{"type":"TEXT","id":"e1"}||""|"#).unwrap().live);
        assert!(from_list("[]", false).is_none() && from_pair("x").is_none());
    }
}
