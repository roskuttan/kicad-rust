//! Runs a program on an STM32F103 without a board, and shows what it says:
//! `arm program.elf [seconds] [pins]`. With `pins` every change of a pin is shown.

use ecad_mcu::{Arm, Stm32, Stop, read};
use std::io::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().ok_or("Name a program.")?;
    let seconds: f64 = args.get(1).map_or(Ok(1.0), |s| s.parse())?;
    let shows = args.iter().any(|a| a == "pins");
    let chip = Stm32::of("STM32F103CBT6").ok_or("There is no such processor.")?;
    let flash = read(&std::fs::read(path)?)?.image(0x0800_0000, chip.flash);
    let mut arm = Arm::new(&flash, chip, Some(8e6));
    if shows {
        arm.watch(0xE000_FFFF_FFFF);
    }
    let mut pins = [ecad_mcu::Pin::Free; 48];
    let begun = std::time::Instant::now();
    loop {
        let stop = arm.run(seconds);
        std::io::stdout().write_all(&arm.said())?;
        match stop {
            Stop::Time => break,
            Stop::Sample(..) => arm.give(0.25),
            Stop::Pins => {
                for (k, old) in pins.iter_mut().enumerate().filter(|_| shows) {
                    let new = arm.pin(k);
                    if new != *old {
                        let port = ['A', 'B', 'C'][k / 16];
                        println!("{:.7} P{port}{} {new:?}", arm.changed(), k % 16);
                        *old = new;
                    }
                }
            }
        }
    }
    let took = begun.elapsed().as_secs_f64();
    eprintln!(
        "{seconds} s in {took:.3} s, {:.1} times as fast, at {} MHz",
        seconds / took,
        arm.hz() / 1e6
    );
    eprintln!("It is at {:#x} now.", arm.place());
    if let Some((at, fault)) = arm.trouble {
        eprintln!("{fault:?} at {at:#x}.");
    }
    Ok(())
}
