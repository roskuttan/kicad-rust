//! Line icons on a 24 by 24 grid.

use zeno::{Cap, Fill, Join, Mask, Stroke, Style, Transform};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Icon {
    After,
    Arc,
    Before,
    Below,
    Bus,
    Circle,
    Line,
    Outline,
    Polygon,
    Rectangle,
    Rounded,
    Ring,
    Ell,
    Zone,
    Check,
    Update,
    Label,
    Pin,
    Lengths,
    Fanout,
    Pointer,
    Text,
    Track,
    Unused,
    Wire,
    Close,
    Copy,
    Cube,
    Delete,
    Eye,
    EyeOff,
    File,
    Fit,
    Flip,
    Folder,
    Lock,
    /// The logo without its stone. `Ui::mark` draws both.
    Mark,
    Stone,
    Move,
    Panels,
    Part,
    Plug,
    Power,
    Redo,
    Save,
    Search,
    Turn,
    Undo,
    What,
}

impl Icon {
    fn path(self) -> &'static str {
        match self {
            Icon::Mark => "M0 0 L23 0 L16 7 L7 7 L7 24 L0 24 Z",
            Icon::Stone => "M14.25 8.5 L20 14.25 L14.25 20 L8.5 14.25 Z",
            Icon::After => "M9.5 6 L15.5 12 L9.5 18",
            Icon::Before => "M14.5 6 L8.5 12 L14.5 18",
            Icon::Below => "M6 9.5 L12 15.5 L18 9.5",
            Icon::Arc => "M4 19 C4 10.7 10.7 4 19 4",
            Icon::Circle => {
                "M20 12 C20 16.4 16.4 20 12 20 C7.6 20 4 16.4 4 12 C4 7.6 7.6 4 12 4 \
                 C16.4 4 20 7.6 20 12 Z"
            }
            Icon::What => {
                "M20 12 C20 16.4 16.4 20 12 20 C7.6 20 4 16.4 4 12 C4 7.6 7.6 4 12 4 \
                 C16.4 4 20 7.6 20 12 Z M9.6 9.8 C9.6 8.4 10.6 7.6 12 7.6 C13.4 7.6 14.4 8.5 \
                 14.4 9.7 C14.4 11.4 12 11.6 12 13.4 M12 16.2 L12 16.3"
            }
            Icon::Plug => {
                "M9 3.5 L9 8 M15 3.5 L15 8 M6.5 8 L17.5 8 L17.5 11.5 C17.5 14.5 15 17 12 17 \
                 C9 17 6.5 14.5 6.5 11.5 Z M12 17 L12 20.5"
            }
            Icon::Line => "M4.5 19.5 L19.5 4.5",
            Icon::File => "M6 3.5 L14 3.5 L18.5 8 L18.5 20.5 L6 20.5 Z M14 3.5 L14 8 L18.5 8",
            Icon::Outline => {
                "M6 4 L18 4 C19.1 4 20 4.9 20 6 L20 18 C20 19.1 19.1 20 18 20 L6 20 \
                 C4.9 20 4 19.1 4 18 L4 6 C4 4.9 4.9 4 6 4 Z M8 8 L8 8.1 M16 8 L16 8.1 \
                 M8 16 L8 16.1 M16 16 L16 16.1"
            }
            Icon::Polygon => "M12 4 L20 10 L17 20 L7 20 L4 10 Z",
            Icon::Rectangle => "M4 6 L20 6 L20 18 L4 18 Z",
            Icon::Rounded => {
                "M8 6 L16 6 C18.2 6 20 7.8 20 10 L20 14 C20 16.2 18.2 18 16 18 L8 18 \
                 C5.8 18 4 16.2 4 14 L4 10 C4 7.8 5.8 6 8 6 Z"
            }
            Icon::Ring => {
                "M20 12 C20 16.4 16.4 20 12 20 C7.6 20 4 16.4 4 12 C4 7.6 7.6 4 12 4 \
                 C16.4 4 20 7.6 20 12 Z M15.2 12 C15.2 13.8 13.8 15.2 12 15.2 \
                 C10.2 15.2 8.8 13.8 8.8 12 C8.8 10.2 10.2 8.8 12 8.8 C13.8 8.8 15.2 10.2 15.2 12 Z"
            }
            Icon::Ell => "M4 5 L12 5 L12 12 L20 12 L20 19 L4 19 Z",
            Icon::Zone => {
                "M4 4 L20 4 L20 20 L4 20 Z M4 10 L10 4 M4 16 L16 4 M5 20 L20 5 M11 20 L20 11 \
                 M17 20 L20 17"
            }
            Icon::Bus => "M4 7 L13 7 L13 20 M4 11 L9 11 L9 20 M17 4 L20 7 M13 12 L17 8 L20 8",
            Icon::Check => "M5 12.5 L10 17.5 L19 7",
            Icon::Update => {
                "M12 3.5 L12 13 M8 9.5 L12 13.5 L16 9.5 M4 14 L4 19 C4 19.6 4.4 20 5 20 L19 20 \
                 C19.6 20 20 19.6 20 19 L20 14"
            }
            Icon::Label => "M3.5 7 L15 7 L20.5 12 L15 17 L3.5 17 Z M8 12 L13 12",
            Icon::Lengths => {
                "M2.5 17 L5 17 L5 8 C5 5.4 8.5 5.4 8.5 8 L8.5 14.5 C8.5 17.1 12 17.1 12 14.5 L12 8 \
                 C12 5.4 15.5 5.4 15.5 8 L15.5 14.5 C15.5 17.1 19 17.1 19 14.5 L19 8 L21.5 8"
            }
            Icon::Fanout => {
                "M8 8 L16 8 L16 16 L8 16 Z M10 8 L10 5.5 L7 2.8 M14 8 L14 5.5 L17 2.8 M10 16 L10 18.5 L7 21.2 \
                 M14 16 L14 18.5 L17 21.2 M8 10 L5.5 10 L2.8 7 M8 14 L5.5 14 L2.8 17 M16 10 L18.5 10 L21.2 7 \
                 M16 14 L18.5 14 L21.2 17"
            }
            Icon::Pointer => "M6 4 L18.5 12.5 L12.6 13.6 L9.5 19 Z",
            Icon::Text => "M5 7.5 L5 5 L19 5 L19 7.5 M12 5 L12 19 M9.5 19 L14.5 19",
            Icon::Track => {
                "M8 6 C8 7.4 6.9 8.5 5.5 8.5 C4.1 8.5 3 7.4 3 6 C3 4.6 4.1 3.5 5.5 3.5 \
                 C6.9 3.5 8 4.6 8 6 Z M21 18 C21 19.4 19.9 20.5 18.5 20.5 C17.1 20.5 16 19.4 16 18 \
                 C16 16.6 17.1 15.5 18.5 15.5 C19.9 15.5 21 16.6 21 18 Z M8 6 L11 6 L16.7 16.2"
            }
            Icon::Unused => "M3.5 12 L11 12 M11 7 L20 17 M20 7 L11 17",
            Icon::Wire => {
                "M7 18 C7 19.1 6.1 20 5 20 C3.9 20 3 19.1 3 18 C3 16.9 3.9 16 5 16 C6.1 16 7 16.9 7 18 Z \
                 M21 6 C21 7.1 20.1 8 19 8 C17.9 8 17 7.1 17 6 C17 4.9 17.9 4 19 4 C20.1 4 21 4.9 21 6 Z \
                 M7 18 L12 18 L12 6 L17 6"
            }
            Icon::Close => "M6 6 L18 18 M18 6 L6 18",
            Icon::Copy => "M9 9 L20 9 L20 20 L9 20 Z M5.5 15 L4 15 L4 4 L15 4 L15 5.5",
            Icon::Cube => {
                "M12 3 L20 7.5 L20 16.5 L12 21 L4 16.5 L4 7.5 Z M4 7.5 L12 12 L20 7.5 M12 12 L12 21"
            }
            Icon::Delete => {
                "M4 6.5 L20 6.5 M9 6.5 L9 4 L15 4 L15 6.5 M6 6.5 L7 20 L17 20 L18 6.5 \
                 M10 10.5 L10 16 M14 10.5 L14 16"
            }
            Icon::Lock => {
                "M5.5 11 L18.5 11 L18.5 20 L5.5 20 Z M8 11 L8 8 C8 5.6 9.7 4 12 4 \
                 C14.3 4 16 5.6 16 8 L16 11"
            }
            Icon::Pin => "M9 4 L15 4 M10 4 L10 10 L6.5 14 L17.5 14 L14 10 L14 4 M12 14 L12 20.5",
            Icon::Move => {
                "M12 3.5 L12 20.5 M3.5 12 L20.5 12 M9.5 6 L12 3.5 L14.5 6 M9.5 18 L12 20.5 L14.5 18 \
                 M6 9.5 L3.5 12 L6 14.5 M18 9.5 L20.5 12 L18 14.5"
            }
            Icon::Redo => {
                "M15.5 4.5 L20 9 L15.5 13.5 M20 9 L9.5 9 C6.5 9 4 11.2 4 14.2 C4 17.2 6.5 19.5 9.5 19.5 L13 19.5"
            }
            Icon::Undo => {
                "M8.5 4.5 L4 9 L8.5 13.5 M4 9 L14.5 9 C17.5 9 20 11.2 20 14.2 C20 17.2 17.5 19.5 14.5 19.5 L11 19.5"
            }
            Icon::Save => {
                "M4 4 L16 4 L20 8 L20 20 L4 20 Z M8 4 L8 9 L15 9 L15 4 M7.5 20 L7.5 14 L16.5 14 L16.5 20"
            }
            Icon::Turn => {
                "M4.5 4.5 L4.5 9.5 L9.5 9.5 M4.8 9.3 C6 6.4 8.8 4.5 12 4.5 C16.1 4.5 19.5 7.9 19.5 12 \
                 C19.5 16.1 16.1 19.5 12 19.5 C8.8 19.5 6.1 17.6 5 14.8"
            }
            Icon::Eye => {
                "M2.5 12 C5 7.2 8.2 5 12 5 C15.8 5 19 7.2 21.5 12 C19 16.8 15.8 19 12 19 \
                 C8.2 19 5 16.8 2.5 12 Z M15 12 C15 13.66 13.66 15 12 15 C10.34 15 9 13.66 9 12 \
                 C9 10.34 10.34 9 12 9 C13.66 9 15 10.34 15 12 Z"
            }
            Icon::EyeOff => {
                "M4 4 L20 20 M9.6 5.3 C10.4 5.1 11.2 5 12 5 C15.8 5 19 7.2 21.5 12 \
                 C20.8 13.4 20 14.5 19.1 15.5 M15.6 18.3 C14.5 18.8 13.3 19 12 19 \
                 C8.2 19 5 16.8 2.5 12 C3.6 9.9 4.9 8.3 6.3 7.2"
            }
            Icon::Fit => "M4 9 L4 4 L9 4 M15 4 L20 4 L20 9 M20 15 L20 20 L15 20 M9 20 L4 20 L4 15",
            Icon::Flip => "M12 3 L12 21 M8.5 7 L3 17 L8.5 17 Z M15.5 7 L21 17 L15.5 17 Z",
            Icon::Folder => {
                "M3 18 L3 6 C3 5.4 3.4 5 4 5 L9 5 L11.5 8 L20 8 C20.6 8 21 8.4 21 9 L21 18 \
                 C21 18.6 20.6 19 20 19 L4 19 C3.4 19 3 18.6 3 18 Z"
            }
            Icon::Panels => {
                "M4 5 L20 5 C20.6 5 21 5.4 21 6 L21 18 C21 18.6 20.6 19 20 19 L4 19 \
                 C3.4 19 3 18.6 3 18 L3 6 C3 5.4 3.4 5 4 5 Z M15 5 L15 19"
            }
            Icon::Part => {
                "M7 5 L17 5 L17 19 L7 19 Z M3 9 L7 9 M3 15 L7 15 M17 9 L21 9 M17 15 L21 15"
            }
            Icon::Power => "M12 3.5 L12 12 M4 12 L20 12 M7.5 16 L16.5 16 M10.5 20 L13.5 20",
            Icon::Search => {
                "M17 11 C17 14.3 14.3 17 11 17 C7.7 17 5 14.3 5 11 C5 7.7 7.7 5 11 5 \
                 C14.3 5 17 7.7 17 11 Z M15.4 15.4 L20 20"
            }
        }
    }

    /// Coverage of a square picture, row by row.
    pub fn pixels(self, size: u32) -> Vec<u8> {
        let mut out = vec![0; (size * size) as usize];
        let scale = size as f32 / 24.0;
        let mut pen = Stroke::new(1.6);
        pen.cap(Cap::Round).join(Join::Round);
        let is_filled = matches!(self, Icon::Mark | Icon::Stone);
        let style = if is_filled { Fill::NonZero.into() } else { Style::from(pen) };
        Mask::new(self.path())
            .style(style)
            .transform(Some(Transform::scale(scale, scale)))
            .size(size, size)
            .render_into(&mut out, None);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_logo_is_filled_and_its_stone_lies_free() {
        for size in [16, 22, 44] {
            let (mark, stone) = (Icon::Mark.pixels(size), Icon::Stone.pixels(size));
            let full = |p: &[u8]| p.iter().filter(|&&v| v > 200).count() as f32 / p.len() as f32;
            assert!(full(&mark) > 0.35 && full(&stone) > 0.05, "{size}");
            assert!(mark.iter().zip(&stone).all(|(&m, &s)| m == 0 || s == 0), "{size}");
        }
    }

    #[test]
    fn every_icon_draws_inside_its_square() {
        use Icon::*;
        for icon in [
            After, Before, Close, Copy, Delete, Eye, EyeOff, Fit, Flip, Folder, Lock, Move, Panels,
            Part, Power, Redo, Save, Search, Turn, Undo, Check, Update, Bus, Label, Lengths,
            Pointer, Text, Track, Unused, Wire, Pin, Fanout,
        ] {
            assert!(zeno::validate_svg(icon.path()).is_ok(), "{icon:?}");
            let p = icon.pixels(24);
            assert!(p.iter().any(|&v| v > 200), "{icon:?} is empty");
            let edge = (0..24).flat_map(|i| [i, 23 * 24 + i, i * 24, i * 24 + 23]);
            assert!(edge.clone().all(|i| p[i] < 40), "{icon:?} is cut off");
        }
    }
}
