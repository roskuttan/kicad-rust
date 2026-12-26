//! The solder mask looks like that of a real board. Needs something that draws, be it slow.

use ecad_board::Board;
use ecad_library::Places;
use ecad_render3d::glam::Vec2;
use ecad_render3d::{Camera, Renderer, Show};
use ecad_space::{Finder, Space};
use std::path::Path;

const SIZE: (u32, u32) = (200, 100);

/// Red, green and blue in the middle of the left half, which has copper below the mask, and of the
/// right half, which has none.
fn drawn(renderer: &mut Renderer, color: &str) -> [[i32; 3]; 2] {
    let mask = |side: &str| format!(r#"(layer "{side}.Mask" (type "Solder Mask") (color "{color}"))"#);
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "test")
        (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user))
        (setup (stackup {} {}))
        (gr_rect (start 0 0) (end 40 20) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts"))
        (segment (start 5 10) (end 12 10) (width 9) (layer "F.Cu") (net "A")))"#,
        mask("F"),
        mask("B"),
    );
    let board = Board::parse(text).unwrap();
    let space = Space::new(&board, &mut Finder::new(Places::of_user(Path::new("."))));
    renderer.set_board(&ecad_scene::build(&board), &space);
    let mut camera = Camera { is_flat: true, ..Camera::default() };
    let [min, max] = renderer.bounds();
    camera.fit(min, max, Vec2::new(SIZE.0 as f32, SIZE.1 as f32));
    let pixels = renderer.image(&camera, SIZE, &Show::default()).unwrap();
    [SIZE.0 / 4, SIZE.0 * 3 / 4].map(|x| {
        let at = ((SIZE.1 / 2 * SIZE.0 + x) * 4) as usize;
        [0, 1, 2].map(|i| i32::from(pixels[at + i]))
    })
}

#[test]
fn copper_is_only_faint_below_the_mask() {
    let mut renderer = match Renderer::headless() {
        Ok((renderer, _)) => renderer,
        Err(e) => return eprintln!("not checked, as nothing draws here: {e:?}"),
    };
    for color in ["Green", "Red", "Blue", "Black", "White", "Purple", "Yellow"] {
        let [on, off] = drawn(&mut renderer, color);
        let steps = [0, 1, 2].map(|i| (on[i] - off[i]).abs());
        println!("{color}: {on:?} on copper, {off:?} beside it");
        assert!(steps.iter().all(|&s| s < 60), "{color}: {on:?} {off:?}");
        assert!(steps.iter().any(|&s| s > 1), "{color}: {on:?} {off:?}");
        for [r, g, b] in [on, off] {
            let is_right = match color {
                "Green" => g > r + 25 && g > b + 15,
                "Red" => r > g + 60 && r > b + 60,
                "Blue" => b > r + 40 && b > g + 25,
                // Copper once made this one brown.
                "Black" => r.max(g).max(b) < 75 && (r - b).abs() < 12,
                "White" => r.min(g).min(b) > 170,
                "Purple" => b > g + 20 && r > g + 5,
                _ => r > b + 60 && g > b + 60,
            };
            assert!(is_right, "{color}: {r} {g} {b}");
        }
    }
}
