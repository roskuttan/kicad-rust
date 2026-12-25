use ecad_geom::*;
use ecad_text::*;

fn bounds(text: &str, style: &Style) -> (Vec2, Vec2) {
    let (mut lo, mut hi) = (Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN));
    layout(text, pt(0, 0), style, |s| {
        for p in s {
            lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
        }
    });
    (lo, hi)
}

fn style() -> Style {
    Style {
        size: pt(MM, MM),
        pen: 150_000,
        angle: Angle::ZERO,
        mirror: false,
        italic: false,
        h_align: Align::Start,
        v_align: Align::Center,
        line_spacing: 1.0,
    }
}

#[test]
fn a_capital_is_as_high_as_its_size() {
    let (lo, hi) = bounds("H", &style());
    assert!((hi.y - lo.y - 1e6).abs() < 1.0, "{}", hi.y - lo.y);
    assert!(lo.x > 0.0);
}

#[test]
fn mirrored_text_goes_the_other_way() {
    let (lo, hi) = bounds("HE", &style());
    let (mlo, mhi) = bounds(
        "HE",
        &Style {
            mirror: true,
            ..style()
        },
    );
    assert!((mlo.x + hi.x).abs() < 1.0 && (mhi.x + lo.x).abs() < 1.0);
}

#[test]
fn turned_text_goes_up() {
    let (lo, hi) = bounds(
        "HEAT",
        &Style {
            angle: Angle(90.0),
            ..style()
        },
    );
    assert!(hi.y < 0.0 && lo.y < -3e6 && (hi.x - lo.x - 1e6).abs() < 1.0);
}

#[test]
fn an_overbar_sits_above_the_letters() {
    let (lo, _) = bounds("HTI", &style());
    let (bar, _) = bounds("~{HTI}", &style());
    assert!(
        (lo.y - bar.y - (0.23 + 1.0 / 21.0) * 1e6).abs() < 2.0,
        "{} {}",
        lo.y,
        bar.y
    );
    assert_eq!(advance("~{RST}", pt(MM, MM)), advance("RST", pt(MM, MM)));
}

#[test]
fn any_character_can_be_drawn() {
    for c in (0..0x11_0000).filter_map(char::from_u32).step_by(7) {
        advance(c.encode_utf8(&mut [0; 4]), pt(MM, MM));
    }
    assert!(advance("Ω漢", pt(MM, MM)) > advance("Ω", pt(MM, MM)));
    assert!(advance("a\tb", pt(MM, MM)) > advance("ab", pt(MM, MM)));
}

#[test]
fn pens() {
    assert_eq!(pen_width(pt(MM, MM), None, false), 125_000);
    assert_eq!(pen_width(pt(MM, MM), None, true), 200_000);
    assert_eq!(pen_width(pt(MM, MM), Some(150_000), true), 240_000);
    assert_eq!(pen_width(pt(MM, MM), Some(900_000), false), 250_000);
}

#[test]
fn breaks_lines_at_spaces() {
    let size = pt(MM, MM);
    let two = advance("ab cd", size);
    assert_eq!(wrap("ab cd ef", two, size), "ab cd\nef");
    assert_eq!(wrap("ab cd\nef", two, size), "ab cd\nef");
    assert_eq!(wrap("abcdefgh i", MM, size), "abcdefgh\ni");
    assert_eq!(wrap("~{ab cd} ef", two, size), "~{ab cd}\nef");
    assert_eq!(wrap("a  b", 100 * MM, size), "a  b");
}

#[test]
fn bounds_hold_the_text() {
    for h_align in [Align::Start, Align::Center, Align::End] {
        for v_align in [Align::Start, Align::Center, Align::End] {
            for mirror in [false, true] {
                let style = Style {
                    h_align,
                    v_align,
                    mirror,
                    ..style()
                };
                let text = "Hg\nlonger";
                let r = ecad_text::bounds(text, pt(0, 0), &style);
                let (lo, hi) = bounds(text, &style);
                assert!(
                    r.contains(lo.round()) && r.contains(hi.round()),
                    "{style:?} {r:?}"
                );
            }
        }
    }
}
