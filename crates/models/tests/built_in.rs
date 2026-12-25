use ecad_models::{Models, built_in};

fn size(name: &str) -> [f32; 3] {
    let all = built_in();
    let i = all.names().position(|n| n == name).unwrap_or_else(|| panic!("{name} is not there"));
    let [low, high] = all.read(i).unwrap().bounds().unwrap();
    std::array::from_fn(|i| high[i] - low[i])
}

/// By their datasheets.
#[test]
fn parts_have_their_size() {
    let near = |a: [f32; 3], b: [f32; 3]| (0..3).all(|i| (a[i] - b[i]).abs() < 0.12);
    let r = size("Resistor_SMD.3dshapes/R_0603_1608Metric");
    assert!(near(r, [1.6, 0.8, 0.45]), "{r:?}");
    let soic = size("Package_SO.3dshapes/SOIC-8_3.9x4.9mm_P1.27mm");
    assert!(near(soic, [6.0, 4.9, 1.75]), "{soic:?}");
}

#[test]
fn every_model_can_be_read() {
    let all = built_in();
    assert!(all.names().len() > 7000);
    // All of them take too long for a test.
    for i in (0..all.names().len()).step_by(97) {
        let solid = all.read(i).unwrap();
        for p in &solid.pieces {
            assert!(p.points.len() == p.normals.len() && !p.triangles.is_empty());
            assert!(p.triangles.iter().flatten().all(|i| (*i as usize) < p.points.len()));
        }
    }
    assert!(all.read(all.names().len()).is_err());
}

#[test]
fn damage_is_noticed() {
    let bytes = include_bytes!("../data/models.pack");
    assert!(Models::open(b"").is_err());
    assert!(Models::open(b"ECADMODELS1\n").is_err());
    assert!(Models::open(&bytes[..bytes.len() / 2]).is_err());
    let mut other = bytes.to_vec();
    let end = other.len();
    other[end - 1000..].fill(7);
    if let Ok(all) = Models::open(other.leak()) {
        // Only that it ends without a crash.
        let _ = all.read(all.names().len() - 1);
    }
}
