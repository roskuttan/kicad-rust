//! Runs a program on an ESP32-C6 without a board, beside a router, and shows what goes over the air:
//! `join flash.bin [seconds] [frames]`.

use ecad_air::router::{Router, Settings};
use ecad_mcu::{Esp, Stop};
use std::io::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().ok_or("Name a program.")?;
    let seconds: f64 = args.get(1).map_or(Ok(1.0), |s| s.parse())?;
    let shows = args.iter().any(|a| a == "frames");
    let mut esp = Esp::new(&std::fs::read(path)?, 4 << 20, 40e6);
    let mut router = Router::new(Settings::default());
    let begun = std::time::Instant::now();
    let mut until = 0.0;
    while until < seconds {
        until += if esp.is_on_air() { 0.5e-3 } else { 0.01 };
        while esp.run(until) != Stop::Time {}
        std::io::stdout().write_all(&esp.said())?;
        for frame in esp.sent() {
            if shows {
                println!("{:.6} > {} MHz {:02x?}", frame.at, frame.megahertz, &frame.bytes[..]);
            }
            router.hear(&frame, &mut |name| esp.passwords(name));
        }
        for frame in router.go_on(until) {
            if shows && frame.bytes[0] != 0x80 {
                println!("{:.6} < {} MHz {:02x?}", frame.at, frame.megahertz, &frame.bytes[..]);
            }
            esp.catch(frame);
        }
        esp.meet(router.macs().collect());
    }
    let took = begun.elapsed().as_secs_f64();
    eprintln!("{until:.2} s in {took:.3} s, {:.1} times as fast", until / took);
    for g in &router.guests {
        eprintln!("{g:02x?}");
    }
    Ok(())
}
