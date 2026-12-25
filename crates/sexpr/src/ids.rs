/// An id made from a name, so importing the same file again gives the same ids.
pub fn id_from(name: &str) -> String {
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
    let mut hash: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    for b in name.bytes() {
        hash = (hash ^ b as u128).wrapping_mul(PRIME);
    }
    // One more round, or names that differ only at the end give similar ids.
    hash = (hash ^ (hash >> 67)).wrapping_mul(PRIME);
    hash ^= hash >> 59;
    let hash = hash & !(0xf << 76) & !(0x3 << 62) | 0x8 << 76 | 0x2 << 62;
    let hex = format!("{hash:032x}");
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

#[cfg(test)]
mod tests {
    use super::id_from;

    #[test]
    fn ids_are_steady_and_differ() {
        assert_eq!(id_from("U1"), id_from("U1"));
        let mut all: Vec<String> = (0..10_000).map(|i| id_from(&format!("pad {i}"))).collect();
        assert!(all.iter().all(|i| i.len() == 36 && i.as_bytes()[14] == b'8'));
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 10_000);
    }
}
