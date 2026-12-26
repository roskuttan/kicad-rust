//! The motors of a running board: a shaft that turns beside each of them on the board, and what each
//! does, with what holds it back, in the list.

use super::Live;
use super::list::{List, STEP, head};
use crate::app::App;
use crate::document::Document;
use crate::theme;
use crate::ui::{Area, Side, Ui, id, text};
use ecad_bench::{Sort, Turning, amps, three};
use ecad_board::Layer;
use std::f64::consts::TAU;

/// The size of a shaft on the board, in points, and how far it is from the part.
const SHAFT: f32 = 15.0;
const AWAY: f32 = 7.0;
/// Room for the words beside it.
const TAG: f32 = 78.0;
/// So many hands stand for one that moves too quickly to be seen.
const BLUR: usize = 14;
/// The size of one in the list.
const SMALL: f32 = 8.0;

/// Draws a shaft with a hand that has gone from one angle to another since the last picture.
fn shaft(ui: &mut Ui, [x, y]: [f32; 2], r: f32, from: f64, to: f64) {
    ui.frame(Area::new(x - r, y - r, 2.0 * r, 2.0 * r), r, theme::PANEL, theme::CONTROL);
    let hand = |ui: &mut Ui, turn: f64, light: f32| {
        let (sin, cos) = (turn * TAU).sin_cos();
        let at = |k: f32| [x + sin as f32 * r * k, y - cos as f32 * r * k];
        ui.line(at(0.0), at(0.78), (r * 0.17).max(1.5), theme::TEXT.fade(light));
    };
    // More than once around looks like once.
    let swept = (to - from).clamp(-1.0, 1.0);
    if swept.abs() < 0.01 {
        hand(ui, to, 1.0);
    } else {
        // As light as a hand is that is at each place for a part of the time only.
        let light = (0.02 / swept.abs()).max(0.16) as f32;
        for k in 0..BLUR {
            hand(ui, to - swept * k as f64 / BLUR as f64, light);
        }
    }
    let hub = r * 0.2;
    ui.fill(Area::new(x - hub, y - hub, 2.0 * hub, 2.0 * hub), hub, theme::TEXT);
}

/// What a motor does, in a few letters.
fn does(m: &Turning) -> String {
    match m.sort {
        Sort::Servo => format!("{:.0}°", 360.0 * m.turns),
        _ if m.is_stuck => "Stuck".to_owned(),
        _ if m.speed.abs() < 0.5 => "Stands".to_owned(),
        _ => format!("{}{}/min", if m.speed < 0.0 { "−" } else { "" }, three(m.speed.abs())),
    }
}

fn kind(sort: Sort) -> &'static str {
    match sort {
        Sort::Plain => "Motor",
        Sort::Fan => "Fan",
        Sort::Stepper => "Stepper",
        Sort::Phases => "Three phases",
        Sort::Servo => "Servo",
    }
}

impl Live {
    /// Whether something that is felt belongs to a motor, which has it in its own list.
    pub(super) fn is_of_motor(&self, part: u32) -> bool {
        self.shown.motors.iter().any(|m| m.part == part)
    }

    pub(super) fn motors(&mut self, ui: &mut Ui, doc: &Document, at: Area, y: &mut f32) {
        let motors = self.shown.motors.clone();
        if motors.is_empty() {
            return;
        }
        head(ui, at, y, "Motors");
        for m in motors.iter().take(self.few(List::Motors, motors.len())) {
            let name = doc.board.footprints[m.part as usize].reference().to_owned();
            let feels: Vec<usize> =
                (0..self.shown.feels.len()).filter(|i| self.shown.feels[*i].0 == m.part).collect();
            let is_open = self.told_motor == Some(m.part);
            let whole = Area::new(at.x, *y, at.w, theme::ROW);
            *y += theme::ROW;
            let mut row = whole.inset(14.0, 0.0);
            let (body, small) = (text(theme::BODY, theme::TEXT), text(theme::SMALL, theme::QUIET));
            let sign = row.cut_left(24.0);
            let from = self.turned.iter().find(|t| t.0 == m.part).map_or(m.turns, |t| t.1);
            shaft(ui, [sign.x + SMALL, sign.y + sign.h / 2.0], SMALL, from, m.turns);
            ui.text(row.cut_right(92.0), Side::Right, &does(m), body.semibold());
            ui.text(row.cut_right(62.0), Side::Right, &amps(m.amps), small);
            let used = ui.text(row, Side::Left, &name, body);
            row.cut_left(used + 8.0);
            ui.text(row, Side::Left, kind(m.sort), small);
            let trouble = match m {
                _ if m.lost > 0 => {
                    let one = if m.lost == 1 { "step" } else { "steps" };
                    Some(format!(
                        "Lost {} {one}: too quick or too much load for its current.",
                        m.lost
                    ))
                }
                _ if m.is_stuck => {
                    Some("Its load is more than it can move. It only gets hot.".to_owned())
                }
                _ => None,
            };
            if let Some(words) = trouble {
                let place = Area::new(at.x + 38.0, *y, at.w - 52.0, 1e4);
                *y += ui.paragraph(place, &words, STEP, text(theme::SMALL, theme::WARNING));
            }
            let feels_now = self.shown.feels.clone();
            for (k, i) in feels.iter().enumerate() {
                // The load is what one changes most.
                if k == 0 || is_open {
                    let own = feels_now[*i].1.name;
                    let bar = Area::new(at.x + at.w / 2.0, *y, at.w / 2.0 - 14.0, theme::ROW);
                    self.mark(ui, format!("feel {name}.{own}"), bar);
                    self.feel_row(ui, doc, at, y, &feels_now, &[*i], [own, ""]);
                }
            }
            if feels.len() > 1 {
                self.data_row(ui, at, y, &name, m.part, is_open);
            }
        }
        self.rest(ui, at, y, List::Motors, motors.len());
    }

    /// Opens and closes what a motor is made for.
    fn data_row(
        &mut self,
        ui: &mut Ui,
        at: Area,
        y: &mut f32,
        name: &str,
        part: u32,
        is_open: bool,
    ) {
        let row = Area::new(at.x, *y, at.w, theme::ROW);
        *y += theme::ROW;
        let r = ui.sense(id(("motor", part)), row);
        self.mark(ui, format!("motor {name}"), row);
        if r.hovered {
            ui.fill(row, 0.0, theme::HOVER);
        }
        let words = if is_open { "Less" } else { "Set what it is made for" };
        ui.text(row.inset(14.0, 0.0), Side::Left, words, text(theme::SMALL, theme::QUIET));
        if r.clicked {
            self.told_motor = (!is_open).then_some(part);
        }
    }
}

impl App {
    /// Draws a shaft beside each motor, or beside the plug that it hangs on.
    pub(super) fn draw_motors(&mut self, doc: &Document, live: &Live, design: Area) {
        for m in &live.shown.motors {
            let Some(footprint) = doc.board.footprints.get(m.part as usize) else { continue };
            if (footprint.side == Layer::B_CU) != self.camera.flipped() {
                continue;
            }
            let body = self.on_screen(doc.body(m.part));
            let edge = self.on_screen(doc.outline());
            // On the side where the board ends sooner, as that is where cables go.
            let spaces = [
                (body.x - edge.x, [-1.0, 0.0]),
                (edge.right() - body.right(), [1.0, 0.0]),
                (body.y - edge.y, [0.0, -1.0]),
                (edge.bottom() - body.bottom(), [0.0, 1.0]),
            ];
            let (_, [dx, dy]) =
                spaces.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or(spaces[0]);
            let far = SHAFT + AWAY;
            // Seen also where the board fills the window.
            let within = |at: f32, from: f32, to: f32| at.min(to - far).max(from + far);
            let x = body.x + body.w / 2.0 + dx * (body.w / 2.0 + far);
            let y = body.y + body.h / 2.0 + dy * (body.h / 2.0 + far);
            let is_seen = design.has([body.x + body.w / 2.0, body.y + body.h / 2.0]);
            let (x, y) = if is_seen {
                (within(x, design.x, design.right()), within(y, design.y, design.bottom()))
            } else {
                (x, y)
            };
            let from = live.turned.iter().find(|t| t.0 == m.part).map_or(m.turns, |t| t.1);
            self.ui.clipped(design, |ui| {
                shaft(ui, [x, y], SHAFT, from, m.turns);
                let place = if x + SHAFT + TAG > design.right() {
                    [x + SHAFT - TAG, y + SHAFT + 4.0]
                } else if dx < 0.0 {
                    [x - SHAFT, y + SHAFT + 4.0]
                } else {
                    [x + SHAFT + 5.0, y - 10.0]
                };
                super::tag(ui, place, "", &does(m));
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_motor_says_what_it_does() {
        let m = Turning {
            part: 0,
            sort: Sort::Plain,
            speed: -120.4,
            turns: 0.5,
            amps: 0.1,
            lost: 0,
            is_stuck: false,
        };
        assert_eq!(does(&m), "−120/min");
        assert_eq!(does(&Turning { speed: 0.0, is_stuck: true, ..m.clone() }), "Stuck");
        assert_eq!(does(&Turning { sort: Sort::Servo, ..m }), "180°");
    }
}
