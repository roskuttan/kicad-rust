//! Coils of `ecad vna`: what they are, and the capacitor that tunes them.

use ecad_advice::Advisor;
use ecad_antenna::Coil;
use ecad_board::Board;
use ecad_vna::Tuning;
use ecad_wave::Touchstone;

/// Says what a coil is and what it needs. Gives what an analyzer would see of it, with and without the capacitor.
pub fn tell(advisor: &Advisor, board: &Board, coil: &Coil, band: Option<[f64; 2]>, chip: Option<f64>) -> [Touchstone; 2] {
    let of = Tuning::of(advisor, board, coil, band);
    println!("{}", of.name);
    println!("  {}", of.about_coil());
    if let Some(words) = of.about_copper() {
        println!("  {words}");
    }
    println!("  {}", of.about_wanted());
    match chip {
        Some(c) => println!("  {}", of.about_need(c)),
        None => println!("  Its chip has a capacitor inside: give it with --chip PF (see its data sheet), and the rest is told."),
    }
    println!("  How sure: {}", Tuning::how_sure());
    [of.seen(0.0), of.seen(of.missing())]
}
