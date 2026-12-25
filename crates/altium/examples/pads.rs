use std::collections::BTreeMap;
fn main() {
    for path in std::env::args().skip(1) {
        let data = std::fs::read(&path).unwrap();
        let file = ecad_altium::Compound::read(&data).unwrap();
        let Some((d, _)) = ecad_altium::Document::read(&file) else { continue };
        println!("== {path}");
        let mut m: BTreeMap<String, usize> = BTreeMap::new();
        for p in &d.pads {
            let m1 = match p.mask {
                ecad_altium::records::Expansion::Manual(_) => "man".to_owned(),
                o => format!("{o:?}"),
            };
            let m2 = match p.paste {
                ecad_altium::records::Expansion::Manual(_) => "man".to_owned(),
                o => format!("{o:?}"),
            };
            *m.entry(format!("layer {} hole {} plated {} mode {:?} mask {m1} paste {m2} tent {:?} hs {:?} sa {} offs {} comp {} net {}", p.head.layer, p.hole > 0, p.plated, p.mode, p.head.tented(), p.hole_shape, p.slot_angle, p.layers.iter().any(|l| l.offset != Default::default()), p.head.component.is_some(), p.head.net.is_some())).or_default() += 1;
        }
        for (k, v) in m {
            println!("{v:5} {k}");
        }
        println!("vias in parts: {}", d.vias.iter().filter(|v| v.head.component.is_some()).count());
        let mut m: BTreeMap<String, usize> = BTreeMap::new();
        for v in &d.vias {
            *m.entry(format!(
                "via {}-{} {:?} mask {:?} hole {} tent {:?}",
                v.start_layer,
                v.end_layer,
                v.mode,
                v.mask,
                v.mask_from_hole,
                v.head.tented()
            ))
            .or_default() += 1;
        }
        for (k, v) in m.iter().take(12) {
            println!("{v:5} {k}");
        }
        for (n, t) in [
            ("track", d.tracks.iter().map(|t| &t.head).collect::<Vec<_>>()),
            ("arc", d.arcs.iter().map(|t| &t.head).collect()),
            ("fill", d.fills.iter().map(|t| &t.head).collect()),
            ("region", d.regions.iter().map(|t| &t.head).collect()),
            ("shape", d.shape_regions.iter().map(|t| &t.head).collect()),
        ] {
            let mut m: BTreeMap<String, usize> = BTreeMap::new();
            for h in t {
                if h.layer <= 32 || (39..57).contains(&h.layer) || h.keepout() || h.layer == 74 {
                    *m.entry(format!(
                        "{n} layer {} comp {} net {} poly {} keep {} outline {} tear {}",
                        h.layer,
                        h.component.is_some(),
                        h.net.is_some(),
                        h.polygon.is_some(),
                        h.keepout(),
                        h.is_outline(),
                        h.is_teardrop()
                    ))
                    .or_default() += 1;
                }
            }
            for (k, v) in m {
                println!("{v:5} {k}");
            }
        }
        let mut m: BTreeMap<String, usize> = BTreeMap::new();
        for r in &d.regions {
            *m.entry(format!(
                "R {:?} poly {} holes {}",
                r.kind,
                r.head.polygon.is_some(),
                r.holes.len().min(1)
            ))
            .or_default() += 1;
        }
        for r in &d.shape_regions {
            *m.entry(format!(
                "S {:?} poly {} holes {}",
                r.kind,
                r.head.polygon.is_some(),
                r.holes.len().min(1)
            ))
            .or_default() += 1;
        }
        for (k, v) in m {
            println!("{v:5} {k}");
        }
    }
}
