//! Splines whose knots go without saying. The kernel only knows those that name them.

use super::file::{Entity, File, Value};
use std::fmt::Write;

#[derive(Clone, Copy)]
enum Kind {
    /// One step from knot to knot, and curves reach their first and last point.
    QuasiUniform,
    Uniform,
    /// Pieces that are joined, each with points of its own.
    Bezier,
}

const NAMES: [(&str, Kind); 3] = [
    ("QUASI_UNIFORM_", Kind::QuasiUniform),
    ("UNIFORM_", Kind::Uniform),
    ("BEZIER_", Kind::Bezier),
];

/// The same file with all knots written out. `None` if they are already.
pub fn spell_out(text: &str) -> Option<String> {
    if !["UNIFORM_CURVE", "UNIFORM_SURFACE", "BEZIER_"].iter().any(|n| text.contains(n)) {
        return None;
    }
    let file = File::new(text).ok()?;
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    out.push_str("DATA;\n");
    for (id, text) in file.all() {
        let _ = match rewritten(&file, id, text) {
            Some(new) => writeln!(out, "#{id}={new};"),
            None => writeln!(out, "#{id}={text};"),
        };
    }
    Some(out)
}

fn rewritten(file: &File, id: u64, text: &str) -> Option<String> {
    let name = |what: &str| {
        NAMES.iter().map(|(n, k)| (format!("{n}{what}"), *k)).find(|(n, _)| {
            // Not in the middle of a longer name.
            text.match_indices(n.as_str()).any(|(i, _)| !text[..i].ends_with(['_', '\'', '.']))
        })
    };
    let is_curve = name("CURVE").is_some();
    let (name, kind) = name("CURVE").or_else(|| name("SURFACE"))?;
    let e: Entity = file.entity(id)?;
    let whole = if is_curve { "B_SPLINE_CURVE" } else { "B_SPLINE_SURFACE" };
    // In a complex record the degree and the points are in another part.
    let values = match e.get(whole) {
        Some(values) => values,
        None => e.get(&name)?.get(1..)?,
    };
    let degree = |i: usize| Some(values.get(i)?.number()? as usize);
    let (degrees, counts) = if is_curve {
        (vec![degree(0)?], vec![values.get(1)?.list().len()])
    } else {
        let rows = values.get(2)?.list();
        (vec![degree(0)?, degree(1)?], vec![rows.len(), rows.first().map(Value::list)?.len()])
    };
    let all = degrees.iter().zip(counts).map(|(d, n)| knots(kind, *d, n));
    let all: Vec<_> = all.collect::<Option<_>>()?;
    let list = |values: Vec<String>| format!("({})", values.join(","));
    let mut added: Vec<String> =
        all.iter().map(|k| list(k.iter().map(|k| k.1.to_string()).collect())).collect();
    added.extend(all.iter().map(|k| list(k.iter().map(|k| format!("{}.", k.0)).collect())));
    added.push(".UNSPECIFIED.".to_owned());
    let added = added.join(",");

    let at = text.find(&name)?;
    let after = text[at + name.len()..].trim_start();
    let new = format!("{}{whole}_WITH_KNOTS", &text[..at]);
    if e.get(whole).is_some() {
        let rest = after.strip_prefix('(')?.trim_start().strip_prefix(')')?;
        return Some(format!("{new}({added}){rest}"));
    }
    Some(format!("{new}{},{added})", after.trim_end().strip_suffix(')')?))
}

/// Each knot and how often it counts.
fn knots(kind: Kind, degree: usize, points: usize) -> Option<Vec<(i64, usize)>> {
    if degree == 0 || points <= degree || points > 100_000 {
        return None;
    }
    let (last, between) = match kind {
        Kind::QuasiUniform => (points - degree, 1),
        Kind::Bezier if (points - 1).is_multiple_of(degree) => ((points - 1) / degree, degree),
        Kind::Bezier => return None,
        Kind::Uniform => {
            return Some((0..=points + degree).map(|i| (i as i64 - degree as i64, 1)).collect());
        }
    };
    let often = |i| if i == 0 || i == last { degree + 1 } else { between };
    Some((0..=last).map(|i| (i as i64, often(i))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_knots() {
        assert!(spell_out("DATA;#1=B_SPLINE_CURVE_WITH_KNOTS('',1,(#2,#3));").is_none());
        let out = spell_out(
            "DATA;#1=QUASI_UNIFORM_CURVE('',2,(#7,#8,#9,#7),.UNSPECIFIED.,.F.,.F.);\n\
             #2=(BEZIER_CURVE()B_SPLINE_CURVE(2,(#7,#8,#9,#7,#8),.U.,.F.,.F.)CURVE());\n\
             #3=UNIFORM_SURFACE('',1,1,((#7,#8),(#8,#9)),.U.,.F.,.F.,.F.);#4=A('BEZIER_CURVE');",
        )
        .unwrap();
        let lines: Vec<&str> = out.lines().skip(1).collect();
        assert_eq!(
            lines,
            [
                "#1=B_SPLINE_CURVE_WITH_KNOTS('',2,(#7,#8,#9,#7),.UNSPECIFIED.,.F.,.F.,(3,1,3),\
                 (0.,1.,2.),.UNSPECIFIED.);",
                "#2=(B_SPLINE_CURVE_WITH_KNOTS((3,2,3),(0.,1.,2.),.UNSPECIFIED.)B_SPLINE_CURVE(2,\
                 (#7,#8,#9,#7,#8),.U.,.F.,.F.)CURVE());",
                "#3=B_SPLINE_SURFACE_WITH_KNOTS('',1,1,((#7,#8),(#8,#9)),.U.,.F.,.F.,.F.,\
                 (1,1,1,1),(1,1,1,1),(-1.,0.,1.,2.),(-1.,0.,1.,2.),.UNSPECIFIED.);",
                "#4=A('BEZIER_CURVE');",
            ]
        );
    }
}
