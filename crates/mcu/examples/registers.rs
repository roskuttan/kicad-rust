//! Takes from the SVD file of a chip what its registers hold after a reset, if that isn't zero:
//! `registers esp32c6.svd > esp32c6.registers`.
//!
//! The files are at <https://github.com/espressif/svd>, under the license Apache-2.0.

use std::collections::BTreeMap;

/// What is between the first pair of a tag, and the attributes of the tag.
fn first<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    all(text, tag).next().map(|t| t.1)
}

fn all<'a>(text: &'a str, tag: &str) -> impl Iterator<Item = (&'a str, &'a str)> + use<'a> {
    let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
    let mut left = text;
    std::iter::from_fn(move || {
        loop {
            let rest = &left[left.find(&open)? + open.len()..];
            if rest.starts_with(['>', ' ']) {
                let begins = rest.find('>')?;
                let ends = rest.find(&close)?;
                left = &rest[ends..];
                return Some((&rest[..begins], &rest[begins + 1..ends]));
            }
            left = rest;
        }
    })
}

fn number(text: &str) -> Option<u32> {
    match text.trim().strip_prefix("0x") {
        Some(t) => u32::from_str_radix(t, 16).ok(),
        None => text.trim().parse().ok(),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("Name an SVD file.")?;
    let text = std::fs::read_to_string(path)?;
    let mut named = BTreeMap::new();
    let mut out = BTreeMap::new();
    for (head, whole) in all(&text, "peripheral") {
        let name = first(whole, "name").unwrap_or_default();
        let base = first(whole, "baseAddress").and_then(number).ok_or("No address.")?;
        let like = head.split('"').nth(1);
        let whole = like.and_then(|l| named.get(l).copied()).unwrap_or(whole);
        named.insert(name, whole);
        for (_, r) in all(whole, "register") {
            let get = |tag| first(r, tag).and_then(number);
            let (at, value) = (get("addressOffset").unwrap_or(0), get("resetValue").unwrap_or(0));
            let (count, step) = (get("dim").unwrap_or(1), get("dimIncrement").unwrap_or(4));
            for k in (0..count).filter(|_| value != 0) {
                out.insert(base + at + k * step, value);
            }
        }
    }
    for (at, value) in out {
        println!("{at:08X} {value:X}");
    }
    Ok(())
}
