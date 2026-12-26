use ecad_mcu::{Arm, read};
use std::io::Write;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().ok_or("Name a program.")?;
    let seconds: f64 = args.get(1).map_or(Ok(1.0), |s| s.parse())?;
    let mut arm = Arm::new(&read(&std::fs::read(path)?)?.image(0x0800_0000, 0x2_0000), 0x5000);
    let begun = std::time::Instant::now();
    arm.run((seconds * 72e6) as u64);
    let took = begun.elapsed().as_secs_f64();
    std::io::stdout().write_all(&arm.said)?;
    eprintln!("{seconds} s in {took:.3} s, {:.0} times as fast", seconds / took);
    if let Some((at, fault)) = arm.trouble {
        eprintln!("{fault:?} at {at:#x}.");
    }
    Ok(())
}
