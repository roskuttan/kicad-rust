//! Compares the loss of 50 ohm tracks between planes with the table that AMD gives for its boards
//! (UG863, "Material Properties and Insertion Losses"), in decibels per inch.

use ecad_signal::field::{Section, Sheet, Strip};
use ecad_signal::loss::Surface;
use ecad_wave::Line;

const MIL: f64 = 0.0254;

fn main() {
    let materials = [
        ("Rogers 4350", 3.48, 0.0057, 0.5),
        ("MEGTRON 6", 3.49, 0.006, 2.0),
        ("I-Speed", 3.25, 0.0074, 2.0),
        ("FR408HRIS", 3.65, 0.0115, 2.0),
        ("FR4 LP 5", 4.4, 0.017, 5.0),
        ("FR4 LP 8", 4.4, 0.017, 8.0),
    ];
    let given: [(f64, [[f64; 6]; 5]); 5] = [
        (2.4, [[0.318, 0.469, 0.474, 0.528, 0.658, 0.692], [0.246, 0.362, 0.367, 0.422, 0.539, 0.565], [0.211, 0.302, 0.308, 0.359, 0.467, 0.488], [0.184, 0.263, 0.272, 0.323, 0.427, 0.444], [0.167, 0.233, 0.246, 0.293, 0.399, 0.414]]),
        (4.0, [[0.452, 0.667, 0.679, 0.765, 0.954, 1.002], [0.354, 0.518, 0.529, 0.616, 0.794, 0.829], [0.306, 0.435, 0.446, 0.531, 0.696, 0.724], [0.270, 0.381, 0.397, 0.481, 0.641, 0.665], [0.246, 0.340, 0.362, 0.440, 0.603, 0.624]]),
        (5.0, [[0.531, 0.774, 0.788, 0.896, 1.126, 1.178], [0.417, 0.604, 0.618, 0.728, 0.942, 0.981], [0.362, 0.509, 0.525, 0.628, 0.831, 0.861], [0.321, 0.447, 0.467, 0.572, 0.768, 0.794], [0.294, 0.400, 0.427, 0.524, 0.724, 0.747]]),
        (6.0, [[0.607, 0.872, 0.890, 1.018, 1.290, 1.356], [0.479, 0.683, 0.699, 0.832, 1.085, 1.134], [0.417, 0.577, 0.596, 0.720, 0.961, 0.999], [0.370, 0.508, 0.532, 0.658, 0.891, 0.924], [0.339, 0.455, 0.487, 0.604, 0.842, 0.871]]),
        (12.9, [[1.099, 1.440, 1.485, 1.754, 2.307, 2.694], [0.882, 1.147, 1.191, 1.466, 1.996, 2.275], [0.775, 0.983, 1.032, 1.294, 1.792, 2.020], [0.695, 0.878, 0.932, 1.198, 1.683, 1.877], [0.642, 0.795, 0.863, 1.115, 1.607, 1.776]]),
    ];
    let args: Vec<f64> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let copper = args.first().copied().unwrap_or(0.0152);
    let rough = args.get(1).copied().unwrap_or(1.0);
    for (m, &(name, permittivity, loss, roughness)) in materials.iter().enumerate() {
        println!("{name}");
        for (w, width) in [4.0, 6.0, 8.0, 10.0, 12.0].into_iter().enumerate() {
            let section = |height: f64| {
                let sheet = Sheet { permittivity, loss, height };
                Section {
                    below: vec![sheet],
                    above: vec![Sheet { height: height + copper, ..sheet }],
                    is_covered: true,
                    coat: None,
                    copper,
                    strips: vec![Strip { left: 0.0, right: width * MIL, is_ground: false }],
                }
            };
            let ohms = |height: f64| {
                let p = section(height).solve().unwrap();
                (p.inductance[0][0] / p.capacitance[0][0]).sqrt()
            };
            let (mut low, mut high) = (0.02, 3.0);
            for _ in 0..30 {
                let middle = f64::midpoint(low, high);
                if ohms(middle) < 50.0 { low = middle } else { high = middle }
            }
            let surface = Surface { resistivity: 1.0 / 4e7, roughness: roughness * rough };
            let line = Line::of_section(&section(low), surface).unwrap();
            print!("  {width:4} mil, {:.2} mm between planes:", 2.0 * low + copper);
            for (ghz, table) in &given {
                let ours = line.loss(ghz * 1e9) * 0.0254;
                let theirs = table[w][m];
                print!("  {ours:.3} {theirs:.3} {:+3.0} %", 100.0 * (ours / theirs - 1.0));
            }
            println!();
        }
    }
}
