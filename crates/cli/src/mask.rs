use ecad_board::Board;
use ecad_space::usual_masks;
use std::path::Path;
use std::process::ExitCode;

/// `ecad mask BOARD COLOR [-o FILE]`
pub fn run(file: &str, color: &str, options: &[&str]) -> crate::Outcome {
    let out = match options {
        [] => file,
        ["-o", out] => out,
        _ => return Err("expected nothing more, or -o and a file".into()),
    };
    let hex = color.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    let known = usual_masks().map(|m| m.0).find(|m| m.eq_ignore_ascii_case(color));
    let Some(color) = known.or(hex.map(|_| color)) else {
        let all: Vec<&str> = usual_masks().map(|m| m.0).collect();
        return Err(format!("{color} is not one of {}, or a colour such as #1A2B3C", all.join(", ")).into());
    };
    let mut board = Board::open(Path::new(file)).map_err(|e| format!("{file}: {e}"))?;
    board.edit("Colour of the solder mask", |e| e.set_mask_color(color))?;
    std::fs::write(out, board.doc.write(Default::default()))?;
    Ok(ExitCode::SUCCESS)
}
