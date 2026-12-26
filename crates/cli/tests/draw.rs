//! Pictures in the colours of a theme.

use ecad_render::look::Look;
use std::process::Command;

const BOARD: &str = r#"(kicad_pcb (version 20260710) (generator "x")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
(gr_rect (start 0 0) (end 50 30) (stroke (width 0.1) (type solid)) (fill none) (layer "Edge.Cuts") (uuid "d")))"#;

#[test]
fn a_picture_has_the_colours_that_were_asked_for() {
    let at = std::env::temp_dir().join(format!("ecad-draw-{}", std::process::id()));
    std::fs::create_dir_all(&at).unwrap();
    let (board, picture) = (at.join("a.kicad_pcb"), at.join("a.png"));
    std::fs::write(&board, BOARD).unwrap();
    let file = at.join("red.json");
    std::fs::write(&file, r##"{"meta": {"name": "Red"}, "board": {"background": "#400000"}}"##).unwrap();
    let draw = |colors: &str| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ecad"));
        command.arg("draw").arg(&board).arg(&picture).args(["--width", "100", "--colors", colors]);
        let out = command.output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let (done, why) = draw("mauve");
    assert!(!done && why.contains("neither dark, light, contrast or kicad"), "{why}");

    // The middle of an empty board is what lies behind it.
    let middle = || {
        let mut read = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&picture).unwrap()));
        read.set_transformations(png::Transformations::IDENTITY);
        let mut read = read.read_info().unwrap();
        let mut pixels = vec![0; read.output_buffer_size().unwrap()];
        let info = read.next_frame(&mut pixels).unwrap();
        let at = (info.height / 2 * info.width + info.width / 2) as usize * 4;
        [pixels[at], pixels[at + 1], pixels[at + 2]]
    };
    for (name, look) in ["dark", "light", "contrast", "kicad"].map(|n| (n, Look::named(n).unwrap())) {
        let (done, why) = draw(name);
        if !done && why.contains("graphics") {
            eprintln!("no graphics card here: {why}");
            break;
        }
        assert!(done, "{name}: {why}");
        assert_eq!(middle(), [0, 1, 2].map(|i| (look.board[i] * 255.0).round() as u8), "{name}");
    }
    let (done, why) = draw(file.to_str().unwrap());
    if done {
        assert_eq!(middle(), [0x40, 0, 0]);
    } else {
        assert!(why.contains("graphics"), "{why}");
    }
    let _ = std::fs::remove_dir_all(&at);
}
