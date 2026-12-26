/// Says "runs", then lets GPIO8 be high for 100 µs and low for 300 µs, again and again, and says each time
/// whether GPIO9 is high. It uses `esp_rom_printf` and `esp_rom_delay_us` of the chip.
const PROGRAM: [u32; 25] = [
    0x00000517, 0x05a50513, 0x400002b7, 0x028280e7, 0x60091437, 0x08000313, 0x56642a23, 0x10000493,
    0x4901d044, 0x0513c404, 0x02b70640, 0x80e74000, 0xc4440402, 0x12c00513, 0x400002b7, 0x040280e7,
    0x00000517, 0x02050513, 0x81a55c4c, 0x09058985, 0x400002b7, 0x028280e7, 0x7572b7f1, 0x000a736e,
    0x00206425,
];

/// The flash with this program in the place of a bootloader.
pub fn flash() -> Vec<u8> {
    let bytes: Vec<u8> = PROGRAM.iter().flat_map(|w| w.to_le_bytes()).collect();
    let words = [0x2002_01E9u32, 0x4081_0000, 0xEE, 13, 0, 0, 0x4081_0000, bytes.len() as u32];
    let mut out: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    out.extend(&bytes);
    out.resize((out.len() + 1).next_multiple_of(16) - 1, 0);
    out.push(bytes.iter().fold(0xEF, |sum, b| sum ^ b));
    // So that it counts as all that is in the flash.
    out.resize(0x8000, 0xFF);
    out.extend([0xAA, 0x50]);
    out
}
