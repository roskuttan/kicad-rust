//! The window with the parts that a person added: packs from others, and sharing the own ones.

use crate::add_parts::{FOOTPRINT, drops, file, notice, pack, server, symbol};
use crate::person::Person;
use ecad_app::app::{Command, Request};
use ecad_app::input::{Event, Key};
use ecad_library::outside::Outside;
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

impl Person {
    fn opens_packs(&mut self) {
        self.app.run(Command::Packs);
        self.waits_for_packs();
    }

    fn waits_for_packs(&mut self) {
        self.wait(0.05);
        while self.app.is_busy_with_packs() || self.app.is_adding_parts() {
            std::thread::sleep(Duration::from_millis(2));
            self.wait(0.01);
        }
        self.wait(0.05);
    }
}

fn with_own(name: &str) -> (Person, PathBuf) {
    let (mut p, dir) = Person::with_schematic(name);
    p.app.own_parts = Some(dir.join("own"));
    (p, dir)
}

#[test]
fn a_pack_is_loaded_whole_and_works_without_a_network() {
    let (mut p, dir) = with_own("packs-load");
    let (address, is_off) = server(pack());
    p.opens_packs();
    assert_eq!(p.app.shown_packs().unwrap(), []);
    // Its address is typed or pasted here.
    p.clicks_button("fetch pack");
    assert!(notice(&p).starts_with("Type the address of the pack first"), "{}", notice(&p));
    p.clicks_button("pack address");
    p.does(Event::Paste(address.clone()));
    p.presses(Key::Enter);
    p.waits_for_packs();
    assert_eq!(p.app.shown_packs().unwrap(), [("Gauges", "1 part, 1 footprint, CC0")]);

    let outside = Outside::in_own(&dir.join("own"));
    let (all, here) = outside.all().0[0].size();
    assert!(here < all, "only its beginning is loaded at first");
    p.clicks_button("load pack 0");
    p.waits_for_packs();
    assert_eq!(notice(&p), "Gauges works without a network now");
    is_off.store(true, Relaxed);
    let (all, here) = outside.all().0[0].size();
    assert_eq!(here, all);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_pack_goes_only_when_the_window_closes() {
    let (mut p, dir) = with_own("packs-remove");
    let packed = dir.join("gauges.pack");
    std::fs::write(&packed, pack()).unwrap();
    drops(&mut p, &[packed]);
    let outside = Outside::in_own(&dir.join("own"));
    p.opens_packs();
    p.clicks_button("remove pack 0");
    assert!(p.app.shown_packs().unwrap().is_empty());
    assert_eq!(outside.all().0.len(), 1, "it can still be brought back");
    p.clicks_button("bring pack back 0");
    p.presses(Key::Escape);
    p.wait(0.05);
    assert!(!p.app.in_window() && outside.all().0.len() == 1);

    p.opens_packs();
    p.clicks_button("remove pack 0");
    p.clicks_button("Done");
    assert!(!p.app.in_window() && outside.all().0.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn own_parts_become_a_pack_for_others() {
    let (mut p, dir) = with_own("packs-share");
    // A field with a file of this computer must not go out.
    let own = symbol("Gauge").replace(
        "(symbol \"Gauge_1_1\"",
        "(property \"Datasheet\" \"/home/somebody/gauge.pdf\" (at 0 0 0)) (symbol \"Gauge_1_1\"",
    );
    let files = [file(&dir, "Gauge.kicad_sym", &own), file(&dir, "Two.kicad_mod", FOOTPRINT)];
    drops(&mut p, &files);
    p.presses(Key::Escape);
    p.presses(Key::Escape);
    p.opens_packs();
    p.clicks_button("share parts");
    p.wait(0.05);
    p.types("My gauges");
    // Nothing is made before one said what others may do.
    assert!(p.app.place_of_button("Make the pack").is_none());
    p.clicks_button("licence CC-BY-4.0");
    p.wait(0.05);
    assert!(p.app.place_of_button("Make the pack").is_none(), "somebody has to be named");
    p.clicks_button("licence CC0-1.0");
    p.clicks_button("Make the pack");
    p.waits_for_packs();
    let (parts, notes) = p.app.packed().expect("it is made");
    assert_eq!(parts, 1);
    assert!(
        notes.iter().any(|n| n.contains("Datasheet named a file of this computer")),
        "{notes:?}"
    );

    p.app.requests.clear();
    p.clicks_button("Save the file…");
    let asks = |r: &Request| matches!(r, Request::NamePack(n) if n == "My gauges");
    assert!(p.app.requests.iter().any(asks));
    // Without its ending it gets one.
    p.does(Event::SavePack(dir.join("My gauges")));
    let made = dir.join("My gauges.pack");
    let bytes = std::fs::read(&made).unwrap();
    assert!(!bytes.windows(8).any(|w| w == b"somebody"));

    // Somebody else has it by dropping it.
    let (mut other, there) = with_own("packs-other");
    drops(&mut other, &[made]);
    other.opens_packs();
    assert_eq!(other.app.shown_packs().unwrap(), [("My gauges", "1 part, 1 footprint, CC0-1.0")]);
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(there).unwrap();
}
