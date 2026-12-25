//! Drill files for the board house's drilling machine.

use crate::drill::{Hole, Machining, Run, Span, SpanKind, Tool, Use, spans};
use crate::{File, Job, Zeros};
use ecad_geom::{Nm, Pt, round};
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ExcellonOptions {
    /// What becomes 0, 0 in the file.
    pub origin: Pt,
    pub inches: bool,
    pub zeros: Zeros,
    /// Puts unplated holes in a file of their own.
    pub separate_bare: bool,
    /// Mills slots along their length instead of drilling them with the G85 command.
    pub route_slots: bool,
    pub mirror_y: bool,
    /// Leaves out all comments.
    pub short_header: bool,
}

/// All drill files of a board. There is always one for the plated through holes.
pub fn excellon(job: &Job, options: &ExcellonOptions) -> Vec<File> {
    let mut all = spans(job.board);
    if options.separate_bare {
        all.push(Span::through(SpanKind::Bare));
    } else {
        all[0].kind = SpanKind::Merged;
    }
    let runs = all.into_iter().map(|s| Run::new(job.board, s));
    runs.filter(|r| !r.holes.is_empty() || r.span.pair() == Span::through(SpanKind::Plated).pair())
        .map(|r| File {
            name: format!("{}{}.drl", job.name, r.span.suffix(job.board)),
            text: Writer { options, out: String::new() }.write(job, &r),
        })
        .collect()
}

struct Writer<'a> {
    options: &'a ExcellonOptions,
    out: String,
}

impl Writer<'_> {
    fn write(mut self, job: &Job, run: &Run) -> String {
        self.header(job, run);
        for (i, tool) in run.tools.iter().enumerate() {
            self.tool(i + 1, tool);
        }
        self.out.push_str("%\nG90\nG05\n");
        for slots in [false, true] {
            for (i, tool) in run.tools.iter().enumerate() {
                let mut holes =
                    run.holes[tool.holes.clone()].iter().filter(|h| h.slot == slots).peekable();
                if holes.peek().is_some() {
                    _ = writeln!(self.out, "T{}", i + 1);
                }
                holes.for_each(|h| self.hole(h));
            }
        }
        self.out.push_str("M30\n");
        self.out
    }

    fn header(&mut self, job: &Job, run: &Run) {
        let o = self.options;
        let out = &mut self.out;
        out.push_str("M48\n");
        if !o.short_header {
            let (program, version, time) =
                (&job.stamp.program, &job.stamp.version, &job.stamp.time);
            let digits = match (o.zeros, o.inches) {
                (Zeros::Decimal, _) => "-:-",
                (_, true) => "2:4",
                (_, false) => "3:3",
            };
            let unit = if o.inches { "inch" } else { "metric" };
            let zeros = match o.zeros {
                Zeros::Decimal => "decimal",
                Zeros::SuppressLeading => "suppress leading zeros",
                Zeros::SuppressTrailing => "suppress trailing zeros",
                Zeros::Keep => "keep zeros",
            };
            _ = write!(
                out,
                "; DRILL file {program} {version} date {time}\n\
                 ; FORMAT={{{digits}/ absolute / {unit} / {zeros}}}\n\
                 ; #@! TF.CreationDate,{time}+00:00\n\
                 ; #@! TF.GenerationSoftware,{program},{program},{version}\n\
                 ; #@! TF.FileFunction,{}\n\
                 FMAT,2\n",
                run.span.function(job.board)
            );
        }
        out.push_str(if o.inches { "INCH" } else { "METRIC" });
        out.push_str(match o.zeros {
            // These name the zeros that are kept.
            Zeros::SuppressLeading => ",TZ\n",
            Zeros::SuppressTrailing => ",LZ\n",
            Zeros::Decimal | Zeros::Keep => "\n",
        });
    }

    fn tool(&mut self, number: usize, t: &Tool) {
        let comments = !self.options.short_header;
        if comments {
            let function = match t.usage {
                Use::Via | Use::BuriedVia => "ViaDrill",
                Use::ViaBackdrill | Use::PadBackdrill => "BackDrill",
                Use::Pad => "ComponentDrill",
                Use::Castellated => "CastellatedDrill",
                Use::PressFit => "ComponentDrill,PressFit",
                Use::Mechanical => "MechanicalDrill",
            };
            _ = writeln!(self.out, "; #@! TA.AperFunction,{function}");
        }
        let (size, digits) = (self.unit(t.diameter), self.digits());
        _ = writeln!(self.out, "T{number}C{size:.digits$}");
        if comments && t.is_backdrill() {
            self.out.push_str("; Backdrill");
            if let Some((least, most)) = t.depth {
                let text = |d: Nm| {
                    let mm = d as f64 / 1e6;
                    format!("{mm:.3}mm ({:.4}\")", mm / 25.4)
                };
                _ = write!(self.out, " stub {}", text(least));
                if most != least {
                    _ = write!(self.out, " to {}", text(most));
                }
            }
            self.out.push_str(", post-machining\n");
        } else if comments && t.machined {
            self.out.push_str("; Post-machining\n");
        }
    }

    fn hole(&mut self, h: &Hole) {
        for (m, side) in h.machining.iter().zip(["front", "back"]) {
            if let Some(m) = m {
                self.machining(m, side);
            }
        }
        if !h.slot {
            self.position(h.at);
            self.out.push('\n');
            return;
        }
        let (from, to) = h.ends();
        if self.options.route_slots {
            self.out.push_str("G00");
            self.position(from);
            self.out.push_str("\nM15\nG01");
            self.position(to);
            self.out.push_str("\nM16\nG05\n");
        } else {
            self.position(from);
            self.out.push_str("G85");
            self.position(to);
            self.out.push_str("\nG05\n");
        }
    }

    fn machining(&mut self, m: &Machining, side: &str) {
        let shape = if m.cone { "countersink" } else { "counterbore" };
        _ = write!(self.out, "; Post-machining {side} {shape}");
        let (digits, unit) = (self.digits(), if self.options.inches { "in" } else { "mm" });
        for (name, value) in [("dia", m.size), ("depth", m.depth)] {
            if value > 0 {
                let value = self.unit(value);
                _ = write!(self.out, " {name} {value:.digits$}{unit}");
            }
        }
        // KiCad keeps tenths of a degree.
        let tenths = round(m.angle * 10.0);
        if m.cone && tenths > 0 {
            let digits = usize::from(tenths % 10 != 0);
            _ = write!(self.out, " angle {:.digits$}deg", tenths as f64 / 10.0);
        }
        self.out.push('\n');
    }

    fn digits(&self) -> usize {
        if self.options.inches { 4 } else { 3 }
    }

    fn unit(&self, v: Nm) -> f64 {
        v as f64 * if self.options.inches { 0.001 / 25_400.0 } else { 1.0 / 1e6 }
    }

    fn position(&mut self, p: Pt) {
        let p = p - self.options.origin;
        let y = if self.options.mirror_y { p.y } else { -p.y };
        for (axis, v) in [('X', p.x), ('Y', y)] {
            self.out.push(axis);
            let v = self.unit(v);
            self.number(v);
        }
    }

    fn number(&mut self, v: f64) {
        let digits = self.digits();
        if self.options.zeros == Zeros::Decimal {
            _ = write!(self.out, "{v:.digits$}");
            while self.out.ends_with('0') {
                self.out.pop();
            }
            if self.out.ends_with('.') {
                self.out.push('0');
            }
            return;
        }
        let v = round((0..digits).fold(v, |v, _| v * 10.0));
        // Three digits before and after the point for millimetres, two and four for inches.
        let width = 6 + usize::from(v < 0);
        _ = match self.options.zeros {
            Zeros::SuppressLeading => write!(self.out, "{v}"),
            Zeros::SuppressTrailing => {
                let text = format!("{v:0width$}");
                let short = text.trim_end_matches('0');
                write!(self.out, "{}", if short.is_empty() { "0" } else { short })
            }
            _ => write!(self.out, "{v:0width$}"),
        };
    }
}
