//! The voltage lost in the copper of a net:
//! `cargo run --release -p ecad-copper --example drop -- BOARD NET FROM.PAD TO.PAD=AMPS ...`
//!
//! `U1=2` instead of `U1.3=2` shares the current among all pads of the part.

use ecad_board::{Board, NetId};
use ecad_copper::Picture;
use ecad_roles::PadRef;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, net, from, takes @ ..] = &args[..] else {
        return Err("give a board, a net, where the current comes from and where it goes".into());
    };
    let board = Board::open(file.as_ref())?;
    let number = board.nets.iter().position(|n| n == net).ok_or("there is no such net")?;
    let net = NetId(number as u32);
    let pad = |name: &str| -> Result<PadRef, String> {
        let (part, pad) = name.split_once('.').ok_or("a pad looks like U1.2")?;
        let mut parts = board.footprints.iter().enumerate();
        let (part, f) =
            parts.find(|(_, f)| f.reference() == part).ok_or("there is no such part")?;
        let is_it = |p: &ecad_board::Pad| p.number == pad && p.net == net;
        let pad = f.pads.iter().position(is_it).ok_or_else(|| format!("{name} is not on it"))?;
        Ok(PadRef { part: part as u32, pad: pad as u32 })
    };
    let from = pad(from)?;
    let mut given = Vec::new();
    for t in takes {
        let (name, amps) = t.split_once('=').ok_or("a current looks like U1.2=0.5")?;
        let amps: f64 = amps.parse()?;
        if name.contains('.') {
            given.push((pad(name)?, amps));
            continue;
        }
        let mut parts = board.footprints.iter().enumerate();
        let (part, f) = parts.find(|(_, f)| f.reference() == name).ok_or("no such part")?;
        let own = f.pads.iter().enumerate().filter(|(_, p)| p.net == net);
        let own: Vec<PadRef> =
            own.map(|(pad, _)| PadRef { part: part as u32, pad: pad as u32 }).collect();
        given.extend(own.iter().map(|&r| (r, amps / own.len() as f64)));
    }
    let start = Instant::now();
    let celsius = std::env::var("CELSIUS").map_or(Ok(20.0), |c| c.parse())?;
    let picture = Picture::new(&board);
    for c in &picture.stack.copper {
        println!("{} {} mm", c.layer.name(), c.thickness);
    }
    let copper = picture.net(net, celsius).ok_or("the net has no copper")?;
    println!("{} voltages, built in {:?}", copper.size(), start.elapsed());
    let start = Instant::now();
    let flow = copper.flow(&given, from, None);
    println!("solved in {:?}", start.elapsed());
    for (pad, amps) in &given {
        let name = format!(
            "{}.{}",
            board.footprints[pad.part as usize].reference(),
            board.footprints[pad.part as usize].pads[pad.pad as usize].number
        );
        let volts = copper.pads.get(pad).map_or(f64::NAN, |&n| flow.volts[n as usize]);
        println!("{name:10} {amps} A  {:9.3} mV", volts * 1e3);
    }
    let mut holes: Vec<_> = copper.holes.iter().map(|h| (copper.through(h, &flow), h)).collect();
    holes.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
    println!("{:.1} mW", copper.watts(&given, &flow) * 1e3);
    for (amps, h) in holes.into_iter().take(4) {
        {
            println!(
                "via at {:.2}, {:.2}: {amps:.2} A",
                f64::from(h.at.x) / 1e6,
                f64::from(h.at.y) / 1e6
            );
        }
    }
    Ok(())
}
