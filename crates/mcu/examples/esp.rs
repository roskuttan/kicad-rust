//! Runs a program on an ESP32-C6 without a board, and shows what it says:
//! `esp flash.bin [seconds] [pins] [say TEXT]`. With `pins` every change of a pin is shown. The text is typed
//! after half a second, with `\n` for the key Enter.

use ecad_mcu::{Esp, Stop};
use std::io::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().ok_or("Name a program.")?;
    let seconds: f64 = args.get(1).map_or(Ok(1.0), |s| s.parse())?;
    let shows = args.iter().any(|a| a == "pins");
    let mut esp = Esp::new(&std::fs::read(path)?, 4 << 20, 40e6);
    if shows {
        esp.watch(0x7FFF_FFFF);
    }
    let mut typed = args.iter().position(|a| a == "say").and_then(|k| args.get(k + 1));
    let mut pins = [ecad_mcu::Pin::Free; 31];
    let begun = std::time::Instant::now();
    let mut until = 0.0;
    while until < seconds {
        until += 0.01;
        if until > 0.5
            && let Some(text) = typed.take()
        {
            esp.hear(text.replace("\\n", "\r").as_bytes());
        }
        loop {
            let stop = esp.run(until);
            std::io::stdout().write_all(&esp.said())?;
            match stop {
                Stop::Time => break,
                Stop::Sample(source, _) => {
                    // Half a volt at the first pin, and a tenth more at each further one.
                    let volts = match source {
                        ecad_mcu::Source::Pin(k) => 0.5 + 0.1 * f64::from(k),
                        _ => 0.0,
                    };
                    esp.give(volts / 1.1);
                }
                Stop::Pins => {
                    for (k, old) in pins.iter_mut().enumerate().filter(|_| shows) {
                        let new = esp.pin(k);
                        if new != *old {
                            println!("{:.7} GPIO{k} {new:?}", esp.changed());
                            *old = new;
                        }
                    }
                }
            }
        }
        if begun.elapsed().as_secs() > 20 {
            break;
        }
    }
    let took = begun.elapsed().as_secs_f64();
    eprintln!(
        "{until:.2} s in {took:.3} s, {:.1} times as fast, at {} MHz",
        until / took,
        esp.hz() / 1e6
    );
    eprintln!("{}", esp.state());
    Ok(())
}
