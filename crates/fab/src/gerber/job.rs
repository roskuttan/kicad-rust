//! The job file: which Gerber file is what, and what the board is made of.

use super::solid::{Form, bounds};
use super::stackup::{EdgeConnector, Level, Sheet, Stackup, mm};
use super::{layer_name, project};
use crate::{File, Job, copper_layers, copper_number};
use ecad_board::{Board, Layer};
use ecad_geom::Rect;
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct JobFile {
    header: Header,
    general_specs: General,
    design_rules: Vec<Rules>,
    files_attributes: Vec<Attributes>,
    material_stackup: Vec<Material>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Header {
    generation_software: Software,
    creation_date: String,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Software {
    vendor: String,
    application: String,
    version: String,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct General {
    project_id: ProjectId,
    size: Size,
    layer_number: usize,
    board_thickness: f64,
    #[serde(skip_serializing_if = "String::is_empty")]
    finish: String,
    #[serde(skip_serializing_if = "is_false")]
    impedance_controlled: bool,
    #[serde(skip_serializing_if = "is_false")]
    castellated: bool,
    #[serde(rename = "Press-fit", skip_serializing_if = "is_false")]
    press_fit: bool,
    #[serde(skip_serializing_if = "is_false")]
    edge_plating: bool,
    #[serde(skip_serializing_if = "is_false")]
    edge_connector: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    edge_connector_bevelled: Option<bool>,
}

fn is_false(b: &bool) -> bool {
    !b
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct ProjectId {
    name: String,
    #[serde(rename = "GUID")]
    guid: String,
    revision: String,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Size {
    x: f64,
    y: f64,
}

/// The smallest lengths on the outer or the inner layers.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Rules {
    layers: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_line_width: Option<f64>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Attributes {
    path: String,
    file_function: String,
    file_polarity: &'static str,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "PascalCase")]
struct Material {
    r#type: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thickness: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    material: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dielectric_constant: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    loss_tangent: Option<String>,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    notes: Option<String>,
}

/// Lists `files`, one for each layer.
pub fn job_file(job: &Job, files: &[(Layer, &str)]) -> File {
    let board = job.board;
    let stackup = Stackup::new(board);
    let mut files = files.to_vec();
    files.sort_by_key(|(layer, _)| place(*layer));
    let content = JobFile {
        header: Header {
            generation_software: Software {
                vendor: job.stamp.program.clone(),
                application: job.stamp.program.clone(),
                version: job.stamp.version.clone(),
            },
            creation_date: format!("{}+00:00", job.stamp.time),
        },
        general_specs: general(job, &stackup),
        design_rules: rules(board),
        files_attributes: files
            .iter()
            .filter_map(|(l, name)| attributes(board, *l, name))
            .collect(),
        material_stackup: materials(board, &stackup),
    };
    // Nothing in it can fail to be written.
    let mut text = serde_json::to_string_pretty(&content).unwrap_or_default();
    text.push('\n');
    File { name: format!("{}-job.gbrjob", job.name), text }
}

fn general(job: &Job, stackup: &Stackup) -> General {
    let board = job.board;
    let [_, guid, _] = project(job);
    let revision = Some(super::revision(job)).filter(|r| !r.is_empty());
    let (width, height) = outline(board).map_or((0, 0), |r| r.size());
    let has = |name: &str| {
        let pads = board.footprints.iter().flat_map(|fp| &fp.pads);
        pads.into_iter().any(|p| crate::drill::pad_property(board, p).is_some_and(|p| p == name))
    };
    let connector = stackup.edge_connector;
    General {
        project_id: ProjectId {
            name: job.name.to_owned(),
            guid,
            revision: revision.unwrap_or("rev?".to_owned()),
        },
        size: Size { x: mm(width as i32), y: mm(height as i32) },
        layer_number: copper_layers(board).count(),
        board_thickness: mm(board.thickness),
        finish: stackup.finish.clone(),
        impedance_controlled: stackup.controlled_impedance,
        castellated: has("pad_prop_castellated"),
        press_fit: has("pad_prop_pressfit"),
        edge_plating: stackup.edge_plating,
        edge_connector: connector != EdgeConnector::None,
        edge_connector_bevelled: (connector != EdgeConnector::None)
            .then_some(connector == EdgeConnector::Bevelled),
    }
}

/// The room the board's edges take up, with their lines.
fn outline(board: &Board) -> Option<Rect> {
    let shapes = board.footprints.iter().flat_map(|fp| &fp.shapes).chain(&board.shapes);
    let shapes = shapes.filter(|s| s.layers.contains(Layer::EDGE));
    let boxes = shapes.map(|s| bounds(&Form::from(&s.geometry), s.width.max(0)));
    boxes.reduce(|a, b| Rect::of([a.min, a.max, b.min, b.max]))
}

fn rules(board: &Board) -> Vec<Rules> {
    let least = |outer: bool| {
        let tracks = board.tracks.iter().filter(|t| t.layer.is_outer_copper() == outer);
        tracks.map(|t| t.width).min().map(mm)
    };
    let mut rules = vec![Rules { layers: "Outer", min_line_width: least(true) }];
    if copper_layers(board).count() > 2 {
        rules.push(Rules { layers: "Inner", min_line_width: least(false) });
    }
    rules
}

/// Where a layer stands in the list.
fn place(layer: Layer) -> usize {
    const ORDER: [Layer; 19] = [
        Layer::F_ADHES,
        Layer::B_ADHES,
        Layer::F_PASTE,
        Layer::B_PASTE,
        Layer::F_SILK,
        Layer::B_SILK,
        Layer::F_MASK,
        Layer::B_MASK,
        Layer::DWGS,
        Layer::CMTS,
        Layer::ECO1,
        Layer::ECO2,
        Layer::EDGE,
        Layer::MARGIN,
        Layer::F_COURTYARD,
        Layer::B_COURTYARD,
        Layer::F_FAB,
        Layer::B_FAB,
        Layer::RESCUE,
    ];
    if let Some(depth) = layer.copper_depth() {
        return depth as usize;
    }
    let at = ORDER.iter().position(|l| *l == layer);
    at.map_or(200 + layer.index(), |i| 100 + i)
}

fn attributes(board: &Board, layer: Layer, path: &str) -> Option<Attributes> {
    let side = if layer.is_back() { "Bot" } else { "Top" };
    let function = match layer {
        Layer::F_ADHES | Layer::B_ADHES => format!("Glue,{side}"),
        Layer::F_PASTE | Layer::B_PASTE => format!("SolderPaste,{side}"),
        Layer::F_SILK | Layer::B_SILK => format!("Legend,{side}"),
        Layer::F_MASK | Layer::B_MASK => format!("SolderMask,{side}"),
        Layer::F_FAB | Layer::B_FAB => format!("AssemblyDrawing,{side}"),
        Layer::EDGE => "Profile".to_owned(),
        Layer::MARGIN | Layer::F_COURTYARD | Layer::B_COURTYARD | Layer::RESCUE => return None,
        l if l.is_copper() => {
            let side = if l.is_outer_copper() { side } else { "Inr" };
            format!("Copper,L{},{side}", copper_number(board, l))
        }
        _ => "Other,User".to_owned(),
    };
    let negative = matches!(layer, Layer::F_MASK | Layer::B_MASK);
    Some(Attributes {
        path: path.to_owned(),
        file_function: function,
        file_polarity: if negative { "Negative" } else { "Positive" },
    })
}

fn materials(board: &Board, stackup: &Stackup) -> Vec<Material> {
    let mut out = Vec::new();
    let copper: Vec<_> = copper_layers(board).map(|l| layer_name(board, l)).collect();
    // How many copper layers there are up to here.
    let mut above = 0;
    for level in &stackup.levels {
        above += usize::from(level.layer.is_some_and(|l| l.is_copper()));
        for (i, sheet) in level.sheets.iter().enumerate() {
            let mut m = material(board, stackup, level, sheet);
            if level.layer.is_none() {
                let (count, i) = (level.sheets.len(), i + 1);
                let (part, note) = match count {
                    1 => (String::new(), String::new()),
                    _ => (format!(" ({i}/{count})"), format!(" - {i}/{count}")),
                };
                let from = copper.get(above.saturating_sub(1)).map_or("", String::as_str);
                let to = copper.get(above).map_or("", String::as_str);
                m.name = format!("{from}/{to}{part}");
                m.notes =
                    Some(format!("Type: dielectric layer {above}{note} (from {from} to {to})"));
            }
            out.push(m);
        }
    }
    out
}

fn material(board: &Board, stackup: &Stackup, level: &Level, sheet: &Sheet) -> Material {
    let mut m = Material { name: level.kind.clone(), ..Material::default() };
    let mut thick = true;
    match level.layer {
        Some(l) if l.is_copper() => {
            m.r#type = "Copper";
            m.name = layer_name(board, l);
        }
        Some(Layer::F_MASK | Layer::B_MASK) => m.r#type = "SolderMask",
        Some(Layer::F_PASTE | Layer::B_PASTE) => (m.r#type, thick) = ("SolderPaste", false),
        Some(_) => (m.r#type, thick) = ("Legend", false),
        None => m.r#type = "Dielectric",
    }
    if stackup.complete {
        m.color = level.color(sheet);
        m.thickness = thick.then(|| mm(sheet.thickness));
    }
    m.material = level.material(sheet);
    if m.material.is_some() && stackup.controlled_impedance {
        let first = &level.sheets[0];
        m.dielectric_constant = (first.permittivity > 1.0).then(|| short(sheet.permittivity));
        m.loss_tangent = (first.loss > 0.0).then(|| short(sheet.loss));
    }
    m
}

/// With at most ten digits.
fn short(value: f64) -> String {
    format!("{value:.9e}").parse::<f64>().unwrap_or(value).to_string()
}
