//! Powers up boards and prints what comes out, to look at many of them quickly.

use ecad_bench::{Bench, Settings, Work, amps};
use ecad_board::Board;
use ecad_intent::Intent;
use ecad_roles::Roles;
use ecad_rules::{NoShapes, Rules};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for file in std::env::args().skip(1) {
        let board = Board::open(file.as_ref())?;
        let roles = Roles::of(&board);
        let intent = Intent::of(&board, &roles, &Rules::load(&board, &NoShapes));
        let start = std::time::Instant::now();
        let bench = Bench::new(&board, &roles, &intent, &Settings::default());
        if std::env::var_os("NETLIST").is_some() {
            print!("{}", bench.to_spice(Work::Normal));
            continue;
        }
        println!("== {file}: {} parts, {} elements", roles.parts.len(), bench.elements.len());
        let (normal, most) = match (bench.run(Work::Normal), bench.run(Work::Most)) {
            (Ok(a), Ok(b)) => (a, b),
            (a, b) => {
                println!("FAILED {:?} {:?}", a.err(), b.err());
                continue;
            }
        };
        println!("   {:.0} ms", start.elapsed().as_secs_f64() * 1e3);
        let name = |n: ecad_board::NetId| board.nets[n.0 as usize].as_str();
        for i in &bench.inputs {
            let part = i.part.map_or("nothing found", |p| &roles.parts[p as usize].reference);
            println!(
                "  in  {} {} V{} at {part}: {}",
                name(i.net),
                i.volts,
                if i.is_guess { "?" } else { "" },
                amps(-normal.amps[i.element][0])
            );
        }
        let at_most = bench.supplies(&most);
        for s in bench.supplies(&normal) {
            let most = at_most.iter().find(|o| o.net == s.net).map_or(0.0, |o| o.amps);
            let from: Vec<String> = s
                .from
                .iter()
                .take(3)
                .map(|&e| {
                    let part = bench.elements[e].part;
                    roles.parts.get(part as usize).map_or("outside".into(), |p| p.reference.clone())
                })
                .collect();
            println!(
                "  {:24} {:7.3} V  want {:?}  {} .. {}  from {}",
                name(s.net),
                s.volts,
                s.wanted,
                amps(s.amps),
                amps(most),
                from.join(" ")
            );
        }
        let mut hot: Vec<u32> = (0..roles.parts.len() as u32).collect();
        hot.sort_by(|a, b| most.watts[*b as usize].total_cmp(&most.watts[*a as usize]));
        for &p in hot.iter().take(6) {
            println!(
                "  heat {} {:.3} W .. {:.3} W, {:.0} °C",
                roles.parts[p as usize].reference,
                normal.watts[p as usize],
                most.watts[p as usize],
                bench.celsius(&most, p)
            );
        }
        for n in bench.notes(&normal, &most, bench.charging()?.as_ref()) {
            println!("  ! {}", n.text);
        }
        for (p, s) in roles.parts.iter().zip(&bench.parts).filter(|(_, s)| !s.says.is_empty()) {
            if std::env::var_os("ALL").is_some() || s.grade == ecad_bench::Grade::Out {
                println!("  {:?} {}: {}", s.grade, p.reference, s.says);
            }
        }
    }
    Ok(())
}
