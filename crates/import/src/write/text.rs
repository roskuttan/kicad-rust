use ecad_geom::{Angle, Nm, Pt, format_mm};
use ecad_sexpr::{Doc, Style};

/// Puts lists in brackets together. Line breaks come at the end, from [`Text::finish`].
#[derive(Clone, Debug, Default)]
pub struct Text(String);

impl Text {
    pub fn open(&mut self, head: &str) -> &mut Text {
        self.space();
        self.0.push('(');
        self.0 += head;
        self
    }

    pub fn close(&mut self) -> &mut Text {
        self.0.push(')');
        self
    }

    fn space(&mut self) {
        if !self.0.is_empty() && !self.0.ends_with('(') {
            self.0.push(' ');
        }
    }

    /// A word without quotes.
    pub fn word(&mut self, word: &str) -> &mut Text {
        self.space();
        self.0 += word;
        self
    }

    pub fn str(&mut self, text: &str) -> &mut Text {
        self.space();
        self.0 += &quoted(text);
        self
    }

    pub fn mm(&mut self, v: Nm) -> &mut Text {
        self.word(&format_mm(v))
    }

    pub fn pt(&mut self, p: Pt) -> &mut Text {
        self.mm(p.x).mm(p.y)
    }

    pub fn number(&mut self, v: f64) -> &mut Text {
        self.word(&number(v))
    }

    pub fn angle(&mut self, a: Angle) -> &mut Text {
        self.number(a.normalized().0)
    }

    /// `(name word)`
    pub fn word_of(&mut self, name: &str, word: &str) -> &mut Text {
        self.open(name).word(word).close()
    }

    pub fn str_of(&mut self, name: &str, text: &str) -> &mut Text {
        self.open(name).str(text).close()
    }

    pub fn mm_of(&mut self, name: &str, v: Nm) -> &mut Text {
        self.open(name).mm(v).close()
    }

    pub fn pt_of(&mut self, name: &str, p: Pt) -> &mut Text {
        self.open(name).pt(p).close()
    }

    pub fn number_of(&mut self, name: &str, v: f64) -> &mut Text {
        self.open(name).number(v).close()
    }

    pub fn yes(&mut self, name: &str, yes: bool) -> &mut Text {
        self.word_of(name, if yes { "yes" } else { "no" })
    }

    /// With KiCad's line breaks.
    pub fn finish(self) -> String {
        let doc = Doc::parse(self.0).expect("what is written here can be read");
        doc.write(Style::Normal)
    }
}

pub fn quoted(text: &str) -> String {
    format!("\"{}\"", ecad_sexpr::escape(text))
}

pub fn number(v: f64) -> String {
    let text = format!("{v:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".to_owned() } else { text.to_owned() }
}
