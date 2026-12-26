//! A small program on an ESP32-C6, begun by the program that is burnt into the chip.

use ecad_mcu::{Chip, Core, Pin, Stop, read};

mod flash;
use flash::{SLEEPER, flash, flash_with};

fn start(chip: &str) -> Core {
    start_with(chip, &flash())
}

fn start_with(chip: &str, flash: &[u8]) -> Core {
    let mut core = Chip::of(chip).unwrap().start(&read(flash).unwrap(), None).unwrap();
    core.set_level(9, true);
    core.watch(1 << 8 | 1 << 9);
    core.reset(true);
    core
}

/// Runs for a time, and gives when GPIO8 changed and to what, and what the program said.
fn run(
    core: &mut Core,
    until: f64,
    mut each: impl FnMut(&mut Core, f64) -> Stop,
) -> (Vec<(f64, Pin)>, String) {
    let (mut edges, mut said) = (Vec::new(), Vec::new());
    loop {
        let stop = each(core, until);
        said.extend(core.said());
        match stop {
            Stop::Time if core.now() >= until - 1e-7 => break,
            Stop::Pins => edges.push((core.changed(), core.pin(8))),
            _ => {}
        }
    }
    edges.dedup_by_key(|e| e.1);
    (edges, String::from_utf8(said).unwrap())
}

#[test]
fn a_program_runs_from_the_flash() {
    let mut core = start("ESP32-C6-WROOM-1-N8");
    let (edges, said) = run(&mut core, 0.05, Core::run);
    assert!(said.starts_with("ESP-ROM:esp32c6-20220919"), "{said}");
    assert!(said.contains("boot:0x8 (SPI_FAST_FLASH_BOOT)"), "{said}");
    assert!(said.contains("runs"), "{said}");
    assert!(said.contains("1 1 1 "), "{said}");
    let highs: Vec<f64> =
        edges.windows(2).filter(|w| w[0].1 == Pin::High).map(|w| w[1].0 - w[0].0).collect();
    assert!(highs.len() > 10, "{edges:?}");
    // The loop of the chip that waits is a few cycles late.
    assert!(highs.iter().all(|h| (h - 100e-6).abs() < 2e-6), "{highs:?}");
}

#[test]
fn it_sleeps_and_its_clock_wakes_it() {
    let mut core = start_with("ESP32-C6", &flash_with(&SLEEPER));
    let (edges, said) = run(&mut core, 0.07, Core::run);
    let up = edges.iter().position(|e| e.1 == Pin::High).unwrap();
    // 2720 ticks of 136 kHz.
    let slept = edges[up + 1].0 - edges[up].0;
    assert!((slept - 0.020).abs() < 20e-6, "{slept}");
    assert!(said.contains("slept") && !said.contains("woke"), "{said}");
    // In deep sleep it lets go of its pins, and 50 ms later it begins anew.
    assert!(core.sleeps());
    assert_eq!(core.pin(8), Pin::Free);
    let (_, said) = run(&mut core, 0.15, Core::run);
    assert!(said.contains("rst:0x5 (SLEEP_WAKEUP)") && said.contains("woke"), "{said}");
    assert!(!core.sleeps());
}

#[test]
fn a_button_at_the_start_waits_for_a_download() {
    let mut core = start("ESP32-C6");
    core.set_level(9, false);
    core.set_level(8, true);
    let (edges, said) = run(&mut core, 0.02, Core::run);
    assert!(said.contains("waiting for download") || said.contains("wait usb download"), "{said}");
    assert!(edges.iter().all(|e| e.1 != Pin::Low));
}

#[test]
fn going_back_changes_nothing() {
    let straight = run(&mut start("ESP32-C6"), 0.04, Core::run);
    let mut chance = 0x1234_5678_9ABC_DEF1u64;
    let mut core = start("ESP32-C6");
    let again = run(&mut core, 0.04, |core, until| {
        chance ^= chance << 13;
        chance ^= chance >> 7;
        chance ^= chance << 17;
        let now = core.now();
        let outer = core.keep();
        core.forget(&outer);
        // Ahead in two pieces, and back once or twice: to the second moment, then to the first.
        if chance % 3 == 0 {
            core.run((now + 20e-6).min(until));
            let inner = core.keep();
            core.run((now + 50e-6).min(until));
            if chance % 2 == 0 {
                core.go_back(&inner);
                core.run((now + 30e-6).min(until));
            }
            core.go_back(&outer);
        }
        core.run((now + 17e-6).min(until))
    });
    assert_eq!(straight, again);
}

#[test]
fn a_program_for_another_chip_is_refused() {
    let mut bytes = flash();
    bytes[12] = 5;
    let chip = Chip::of("ESP32-C6-MINI-1-N4").unwrap();
    let said = chip.start(&read(&bytes).unwrap(), None).unwrap_err();
    assert_eq!(said, "This program is for an ESP32-C3, and here is an ESP32-C6.");
    assert_eq!(Chip::of("ESP32-C61-WROOM-1").map(|c| c.name()), None);
}
