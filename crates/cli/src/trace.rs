use crate::Outcome;
use ecad_schematic::{Design, Nets};
use ecad_sexpr::markup::unescape;
use std::path::Path;
use std::process::ExitCode;

/// `ecad trace SCHEMATIC NET PAGE.kicad_sch`
pub fn run(top: &str, name: &str, out: &str) -> Outcome {
    if !out.ends_with(".kicad_sch") {
        return Err("the page to write has to end with .kicad_sch".into());
    }
    let design = Design::load(Path::new(top)).map_err(|e| format!("{top}: {e}"))?;
    let nets = Nets::new(&design);
    let wanted = name.to_lowercase();
    let full = |n: &str| unescape(n).to_lowercase();
    let own = |n: &str| unescape(n.rsplit('/').next().unwrap_or(n)).to_lowercase();
    let place = |f: &dyn Fn(&str) -> String| nets.all.iter().position(|n| f(&n.name) == wanted);
    let net = place(&full).or_else(|| place(&own)).ok_or_else(|| format!("there is no net '{name}'"))?;
    let Some(trace) = ecad_trace::trace(&design, &nets, net) else {
        return Err(format!("'{name}' is a supply, a ground or a bus, not one signal").into());
    };
    for s in &trace.signals {
        let from = s.source.as_ref().map_or("nothing", |e| &e.reference);
        let ends: Vec<&str> = s.nets.iter().flat_map(|n| &n.ends).map(|e| e.reference.as_str()).collect();
        println!("{} from {from} to {}", unescape(&nets.all[s.nets[0].net].name), ends.join(", "));
    }
    std::fs::write(out, trace.design.pages[0].1.doc.write(Default::default()))?;
    eprintln!("saved {out}");
    Ok(ExitCode::SUCCESS)
}
