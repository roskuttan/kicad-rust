//! Tells the circuits of boards, which carry the mains, and what keeps them apart.

use ecad_board::Board;
use ecad_roles::Roles;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for file in std::env::args().skip(1) {
        let board = Board::open(file.as_ref())?;
        let roles = Roles::of(&board);
        let c = ecad_isolation::circuits(&board, &roles);
        println!("== {file}: {} circuits", c.all.len());
        for (i, one) in c.all.iter().enumerate() {
            let names: Vec<&str> = one.nets.iter().map(|n| board.nets[n.0 as usize].as_str()).take(8).collect();
            println!("  {i} {:?}: {} nets, {}", one.carries, one.nets.len(), names.join(" "));
        }
        for b in &c.barriers {
            println!("  {} {} isolates {:?}", b.what, b.reference, b.sides);
        }
        for b in &c.bridged {
            println!("  {} {} is bridged", b.what, b.reference);
        }
        let mains: Vec<_> = (0..board.nets.len() as u32).map(ecad_board::NetId).filter(|n| c.is_mains(*n)).collect();
        if let Some((gap, layer, at)) = ecad_copper::Picture::new(&board).gap(&mains) {
            let mm = |nm: i32| f64::from(nm) / 1e6;
            println!("  smallest gap around the mains: {:.3} mm on {} at {:.2}, {:.2}", mm(gap), layer.name(), mm(at.x), mm(at.y));
        }
        for l in ecad_isolation::lacks(&board, &roles) {
            println!("  ! {}", l.text);
        }
        println!("  wires: {:?}", c.wires.iter().map(|w| w.iter().map(|n| board.nets[n.0 as usize].as_str()).collect::<Vec<_>>()).collect::<Vec<_>>());
    }
    Ok(())
}
