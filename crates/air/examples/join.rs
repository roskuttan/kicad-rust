//! Runs a program on an ESP32-C6 without a board, beside a router, and shows what goes over the air:
//! `join flash.bin [seconds] [frames] [internet] [phone] [real]`.

use ecad_air::{World, net::Net, router::Settings};
use ecad_mcu::{Esp, Stop};
use std::io::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().ok_or("Name a program.")?;
    let seconds: f64 = args.get(1).map_or(Ok(1.0), |s| s.parse())?;
    let has = |word: &str| args.iter().any(|a| a == word);
    let shows = has("frames");
    let mut esp = Esp::new(&std::fs::read(path)?, 4 << 20, 40e6);
    let settings = Settings { has_internet: has("internet"), ..Settings::default() };
    let mut world = World::new(settings, Net::today());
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
            world.hear(&frame, &mut |name| esp.passwords(name));
        }
        for frame in world.go_on(until) {
            if shows && frame.bytes[0] != 0x80 {
                println!("{:.6} < {} MHz {:02x?}", frame.at, frame.megahertz, &frame.bytes[..]);
            }
            esp.catch(frame);
        }
        if has("phone")
            && world.phone.step().is_none()
            && let Some(open) = world.phone.open.first()
        {
            let (mac, words) = (open.mac, esp.passwords(&open.name));
            eprintln!(
                "The phone joins {}, passwords {words:?}",
                String::from_utf8_lossy(&open.name)
            );
            world.phone.join(Some(mac), words, until);
        }
        esp.meet(world.macs().collect());
        let ahead = until - begun.elapsed().as_secs_f64();
        if has("real") && ahead > 0.0 {
            std::thread::sleep(std::time::Duration::from_secs_f64(ahead));
        }
    }
    let took = begun.elapsed().as_secs_f64();
    eprintln!("{until:.2} s in {took:.3} s, {:.1} times as fast", until / took);
    for h in &world.net.homes {
        eprintln!(
            "{:02x?} has {}, its page is at 127.0.0.1:{}",
            h.mac,
            h.address,
            h.page.unwrap_or(0)
        );
    }
    eprintln!("Wanted: {:?}", world.net.wants);
    Ok(())
}
