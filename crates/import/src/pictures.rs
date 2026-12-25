//! Pictures in formats KiCad can show.

use ecad_geom::Vec2;
use ecad_project::Picture;

/// The picture as a PNG or JPEG file, with its natural size in nanometres. `None` if it is in a
/// format we do not know.
pub fn picture(file: &[u8]) -> Option<(Vec<u8>, Vec2)> {
    let known = file.starts_with(b"\x89PNG\r\n\x1a\n") || file.starts_with(b"\xff\xd8\xff");
    let mut p = Picture::parse(file.to_vec())?;
    let mut data = file.to_vec();
    if !known {
        data = png(p.width, p.height, p.pixels())?;
        p = Picture::parse(data.clone())?;
    }
    Some((data, p.size(1.0)))
}

fn png(width: u32, height: u32, pixels: &[u8]) -> Option<Vec<u8>> {
    if pixels.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, width, height);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    let mut w = e.write_header().ok()?;
    w.write_image_data(pixels).ok()?;
    w.finish().ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitmaps_become_png() {
        // One red pixel.
        let mut bmp =
            b"BM\x3a\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x01\0\0\0\x01\0\0\0\x01\0\x18\0".to_vec();
        bmp.extend([0; 24]);
        bmp.extend([0, 0, 255, 0]);
        let (data, size) = picture(&bmp).unwrap();
        assert!(data.starts_with(b"\x89PNG"));
        assert_eq!(size.x.round(), 84_667.0);
        assert!(picture(b"<svg/>").is_none());
    }
}
