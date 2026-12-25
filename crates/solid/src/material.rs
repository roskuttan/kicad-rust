/// What a surface looks like.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Material {
    /// Red, green and blue as on screen, 0 to 1.
    pub color: [f32; 3],
    /// 1 for a surface one cannot see through.
    pub opacity: f32,
    pub metal: bool,
    /// 0 is a mirror, 1 is chalk.
    pub roughness: f32,
}

impl Default for Material {
    /// Grey plastic, for surfaces without a colour.
    fn default() -> Material {
        Material::of([0.6, 0.6, 0.6], 1.0)
    }
}

impl Material {
    /// Model files only tell a colour. Those of metals are typical enough to guess the rest: light
    /// grey for tin, nickel and steel, and light yellow or brown for gold and copper.
    pub fn of(color: [f32; 3], opacity: f32) -> Material {
        let color = color.map(|c| c.clamp(0.0, 1.0));
        let opacity = opacity.clamp(0.0, 1.0);
        let [r, g, b] = color;
        let most = r.max(g).max(b);
        let least = r.min(g).min(b);
        let vivid = if most > 0.0 { (most - least) / most } else { 0.0 };
        let is_grey = vivid < 0.13 && (0.62..0.88).contains(&most);
        let is_gold = (0.7..=1.0).contains(&r)
            && r > g
            && g > b
            && (0.6..0.93).contains(&(g / r))
            && (0.2..0.75).contains(&(b / r))
            && g - b > 0.4 * (r - b);
        let is_copper = (0.6..0.96).contains(&r)
            && (0.3..0.45).contains(&(g / r))
            && (0.08..0.4).contains(&(b / r));
        let metal = opacity == 1.0 && (is_grey || is_gold || is_copper);
        let roughness = if metal {
            0.32
        } else if opacity < 1.0 {
            0.12
        } else {
            0.5
        };
        Material { color, opacity, metal, roughness }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The colours that KiCad's own library uses.
    #[test]
    fn tells_metal_from_plastic() {
        let is_metal = |r, g, b| Material::of([r, g, b], 1.0).metal;
        assert!(is_metal(0.824, 0.820, 0.781), "pins");
        assert!(is_metal(0.859, 0.738, 0.496), "gold pins");
        assert!(is_metal(0.7038, 0.27048, 0.0828), "copper");
        assert!(!is_metal(0.148, 0.145, 0.145), "black body");
        assert!(!is_metal(0.895, 0.891, 0.813), "white body");
        assert!(!is_metal(0.690, 0.664, 0.598), "light brown body");
        assert!(!is_metal(0.809, 0.426, 0.148), "orange body");
        assert!(!is_metal(0.700, 0.100, 0.050), "red body");
        assert!(!is_metal(0.832, 0.680, 0.066), "yellow body");
        assert!(!is_metal(0.137, 0.402, 0.727), "blue body");
        assert!(!is_metal(0.379, 0.270, 0.215), "brown body");
    }
}
