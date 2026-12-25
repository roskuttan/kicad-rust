//! Where light comes from: a dome over the board and the same below it. Each piece of the domes
//! gets a picture of the board from its side, which tells what lies in shadow.

use glam::{Mat4, Vec3, vec3};

/// Half of them above the board.
pub const LIGHTS: usize = 16;

#[derive(Clone, Copy, Debug)]
pub struct Light {
    pub towards: Vec3,
    pub power: f32,
}

/// Another set for each `round`. Together they fill the domes evenly.
pub fn dome(round: u32) -> [Light; LIGHTS] {
    let part = |k: f32| (0.5 + round as f32 * k).fract();
    let key = vec3(-0.45, 0.55, 0.75).normalize();
    let half = LIGHTS / 2;
    let mut out = [Light { towards: Vec3::Z, power: 0.0 }; LIGHTS];
    let mut sum = 0.0;
    for i in 0..half {
        // Evenly over the height covers the dome evenly.
        let z = (i as f32 + part(0.754_877_7)) / half as f32;
        let around = std::f32::consts::TAU * (i as f32 * 0.618_034 + part(0.569_840_3));
        let r = (1.0 - z * z).sqrt();
        let towards = vec3(r * around.cos(), r * around.sin(), z);
        let power = 0.55 + 1.6 * towards.dot(key).max(0.0).powi(3);
        sum += power * z;
        out[i] = Light { towards, power };
        out[i + half] = Light { towards: vec3(towards.x, towards.y, -z), power };
    }
    // What lies flat and open is lit by exactly 1.
    out.iter_mut().for_each(|l| l.power /= sum);
    out
}

/// From the board to a light's picture that shows everything within `seen`, with room for all that
/// could throw a shadow on it from within `all`. Also gives the width of what it shows.
pub fn place(towards: Vec3, seen: [Vec3; 2], all: [Vec3; 2]) -> (Mat4, f32) {
    let up = if towards.z.abs() > 0.9 { Vec3::Y } else { Vec3::Z };
    let view = Mat4::look_to_rh(Vec3::ZERO, -towards, up);
    let reach = |b: [Vec3; 2]| {
        let corners = (0..8).map(|i| {
            let pick = |bit: usize| b[i >> bit & 1][bit];
            view.transform_point3(vec3(pick(0), pick(1), pick(2)))
        });
        corners.fold([Vec3::INFINITY, Vec3::NEG_INFINITY], |[a, b], c| [a.min(c), b.max(c)])
    };
    let ([min, max], depth) = (reach(seen), reach(all));
    let room = (max - min) * 0.01 + 0.01;
    let (min, max) = (min - room, max + room);
    let (near, far) = (-depth[1].z - 0.1, -depth[0].z + 0.1);
    let project = Mat4::orthographic_rh(min.x, max.x, min.y, max.y, near, far);
    (project * view, (max.x - min.x).max(max.y - min.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lights_flat_things_evenly() {
        for round in 0..20 {
            let up: f32 = dome(round).iter().map(|l| l.power * l.towards.z.max(0.0)).sum();
            assert!((up - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn sees_the_whole_board() {
        let all = [vec3(-50.0, -40.0, -3.0), vec3(50.0, 40.0, 12.0)];
        for l in dome(0) {
            let (m, _) = place(l.towards, all, all);
            for p in [all[0], all[1], vec3(-50.0, 40.0, 12.0)] {
                let p = m.project_point3(p);
                assert!(p.x.abs() < 1.0 && p.y.abs() < 1.0 && (0.0..1.0).contains(&p.z), "{p}");
            }
            // What is nearer to the light has a smaller depth.
            assert!(m.project_point3(l.towards).z < m.project_point3(Vec3::ZERO).z);
        }
    }
}
