//! Runs a program on an ATmega328P without a board, and shows what it says:
//! `avr program.elf [seconds]`.

use ecad_mcu::{Avr, Model, Stop, read};
use std::io::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().ok_or("Name a program.")?;
    let seconds: f64 = args.get(1).map_or(Ok(1.0), |s| s.parse())?;
    let model = Model::of("ATMEGA328P").ok_or("There is no such processor.")?;
    let mut avr = Avr::new(&read(&std::fs::read(path)?)?.image(0, 0x8000), 16e6, model);
    let end = (seconds * 16e6) as u64;
    let begun = std::time::Instant::now();
    loop {
        let stop = avr.run(end);
        std::io::stdout().write_all(&avr.said())?;
        match stop {
            Stop::Time => break,
            Stop::Sample(..) => avr.give(0.5),
            Stop::Pins => {}
        }
    }
    let took = begun.elapsed().as_secs_f64();
    eprintln!("{seconds} s in {took:.3} s, {:.0} times as fast", seconds / took);
    eprintln!("It is at {:#x} now.", avr.place());
    if let Some(at) = avr.trouble {
        eprintln!("Unknown instruction at {at:#x}.");
    }
    Ok(())
}
