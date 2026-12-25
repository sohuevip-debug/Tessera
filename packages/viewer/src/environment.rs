//! Analytic softbox environment, ported from Tau.
//!
//! Source of truth: `libs/types/src/constants/viewer-render-profile.constants.ts`
//! (`resolveViewerEnvironmentCards`, `evaluateViewerStudioRadiance`). Tau evaluates this function in
//! every renderer (including headless captures) so that all backends agree by construction. Tessera
//! evaluates the same function on the CPU here and uploads the resolved cards so the WGSL shader can
//! evaluate it per fragment with the same numbers.

use crate::profile::{SoftboxCard, SOFTBOX_CARDS, SOFTBOX_SURROUND, SoftboxSurround};

/// Maximum number of cards an environment may hold (`viewerEnvironmentMaxCards`).
pub const MAX_CARDS: usize = 16;

/// A card resolved to its planar frame, in the environment's space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedCard {
    pub centre: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub half_width: f32,
    pub half_height: f32,
    pub corner: f32,
    pub feather: f32,
    pub radiance: f32,
    /// Cosine of the angle from the centre beyond which the card contributes nothing.
    pub cosine_reach: f32,
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / len, v[1] / len, v[2] / len]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Resolve one card to its planar frame, mirroring Tau's `resolveViewerEnvironmentCards`.
pub fn resolve_card(card: &SoftboxCard) -> Result<ResolvedCard, String> {
    let length = (card.direction[0] * card.direction[0]
        + card.direction[1] * card.direction[1]
        + card.direction[2] * card.direction[2])
        .sqrt();
    if length == 0.0 {
        return Err("An environment card needs a non-zero direction.".into());
    }
    if card.size.iter().any(|d| *d < 0.1 || *d > 170.0) {
        return Err("An environment card's size must lie in [0.1, 170] degrees.".into());
    }
    let centre = [card.direction[0] / length, card.direction[1] / length, card.direction[2] / length];
    // Up is +Y projected onto the card's tangent plane (-Z at the zenith, +Z at the nadir).
    let projected_up = [
        -centre[1] * centre[0],
        1.0 - centre[1] * centre[1],
        -centre[1] * centre[2],
    ];
    let projected_len =
        (projected_up[0] * projected_up[0] + projected_up[1] * projected_up[1] + projected_up[2] * projected_up[2]).sqrt();
    let base_up = if projected_len < 1e-6 {
        [0.0, 0.0, if centre[1] > 0.0 { -1.0 } else { 1.0 }]
    } else {
        normalize(projected_up)
    };
    let base_right = cross(base_up, centre);
    // Counter-clockwise as seen from the subject looking along +centre: a positive turn about -centre.
    let roll = card.roll_degrees.to_radians();
    let (sin, cos) = roll.sin_cos();
    let axis = [-centre[0], -centre[1], -centre[2]];
    let turn = |v: [f32; 3]| -> [f32; 3] {
        let w = cross(axis, v);
        [
            v[0] * cos + w[0] * sin,
            v[1] * cos + w[1] * sin,
            v[2] * cos + w[2] * sin,
        ]
    };
    let half_width = ((card.size[0] * 0.5).to_radians()).tan();
    let half_height = ((card.size[1] * 0.5).to_radians()).tan();
    Ok(ResolvedCard {
        centre,
        right: turn(base_right),
        up: turn(base_up),
        half_width,
        half_height,
        corner: card.roundness * half_width.min(half_height),
        feather: card.feather_degrees.to_radians(),
        radiance: card.radiance,
        cosine_reach: (half_width.hypot(half_height)).atan().cos(),
    })
}

/// Resolve every card of an environment, rejecting invalid ones.
pub fn resolve_cards(cards: &[SoftboxCard]) -> Result<Vec<ResolvedCard>, String> {
    if cards.len() > MAX_CARDS {
        return Err(format!("An environment holds at most {MAX_CARDS} cards."));
    }
    cards.iter().map(resolve_card).collect()
}

/// An analytic studio environment: surround plus resolved cards.
#[derive(Debug, Clone)]
pub struct StudioEnvironment {
    pub surround: SoftboxSurround,
    pub cards: Vec<ResolvedCard>,
}

impl StudioEnvironment {
    /// The profile's softbox studio.
    pub fn softbox() -> Self {
        Self::from_cards(SOFTBOX_SURROUND, &SOFTBOX_CARDS).expect("the upstream softbox is valid")
    }

    pub fn from_cards(surround: SoftboxSurround, cards: &[SoftboxCard]) -> Result<Self, String> {
        Ok(Self { surround, cards: resolve_cards(cards)? })
    }

    /// Linear radiance in a unit direction of the environment's frame (+Y up).
    pub fn radiance(&self, direction: [f32; 3]) -> f32 {
        let [x, y, z] = direction;
        let s = self.surround;
        let mut radiance = if y >= 0.0 {
            s.horizon + (s.zenith - s.horizon) * smoothstep01(y)
        } else {
            s.horizon + (s.nadir - s.horizon) * smoothstep01(-y)
        };
        for card in &self.cards {
            let facing = x * card.centre[0] + y * card.centre[1] + z * card.centre[2];
            if facing < card.cosine_reach {
                continue;
            }
            // Gnomonic projection onto the card's tangent plane, relative to its centre.
            let px = x / facing - card.centre[0];
            let py = y / facing - card.centre[1];
            let pz = z / facing - card.centre[2];
            let u = (px * card.right[0] + py * card.right[1] + pz * card.right[2]).abs()
                - card.half_width
                + card.corner;
            let v = (px * card.up[0] + py * card.up[1] + pz * card.up[2]).abs()
                - card.half_height
                + card.corner;
            let distance = u.max(0.0).hypot(v.max(0.0)) + u.max(v).min(0.0) - card.corner;
            let coverage = if card.feather > 0.0 {
                1.0 - smoothstep01(((distance + card.feather) / card.feather).clamp(0.0, 1.0))
            } else if distance <= 0.0 {
                1.0
            } else {
                0.0
            };
            radiance += card.radiance * coverage;
        }
        radiance
    }
}

fn smoothstep01(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// Real spherical-harmonics basis up to l = 4 (25 coefficients), Three.js order (`m = -l..l`, with
/// the l = 1 band ordered `y, z, x` and the l = 2 band `xy, yz, 3z²-1, xz, x²-y²`).
pub fn sh_basis(d: [f32; 3]) -> [f32; 25] {
    let [x, y, z] = d;
    let x2 = x * x;
    let y2 = y * y;
    let z2 = z * z;
    [
        0.282_094_79,
        0.488_602_5 * y,
        0.488_602_5 * z,
        0.488_602_5 * x,
        1.092_548_4 * x * y,
        1.092_548_4 * y * z,
        0.315_391_57 * (3.0 * z2 - 1.0),
        1.092_548_4 * x * z,
        0.546_274_2 * (x2 - y2),
        0.590_043_59 * y * (3.0 * x2 - y2),
        2.890_611_4 * x * y * z,
        0.457_045_8 * y * (5.0 * z2 - 1.0),
        0.373_176_33 * (5.0 * z2 * z - 3.0 * z),
        0.457_045_8 * x * (5.0 * z2 - 1.0),
        1.445_305_7 * z * (x2 - y2),
        0.590_043_59 * x * (x2 - 3.0 * y2),
        2.503_342_9 * x * y * (x2 - y2),
        1.770_130_8 * y * z * (3.0 * x2 - y2),
        0.946_174_7 * x * y * (7.0 * z2 - 1.0),
        0.669_046_5 * y * z * (7.0 * z2 - 3.0),
        0.105_785_55 * (35.0 * z2 * z2 - 30.0 * z2 + 3.0),
        0.669_046_5 * x * z * (7.0 * z2 - 3.0),
        0.473_087_35 * (x2 - y2) * (7.0 * z2 - 1.0),
        1.770_130_8 * x * z * (x2 - 3.0 * y2),
        0.625_835_74 * (x2 * x2 - 6.0 * x2 * y2 + y2 * y2),
    ]
}

/// Cosine-lobe convolution factors of the l = 0..4 bands (Ramamoorthi & Hanrahan 2001).
const SH_COSINE_BANDS: [f32; 5] = [
    std::f32::consts::PI,
    2.0 * std::f32::consts::PI / 3.0,
    std::f32::consts::PI / 4.0,
    0.0,
    -std::f32::consts::PI / 24.0,
];
const SH_BAND: [usize; 25] = [0, 1, 1, 1, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 4, 4, 4];

impl StudioEnvironment {
    /// Irradiance spherical-harmonics coefficients: `E(n) = Σ sh[i] · Y_i(n)` with
    /// `E(n) = ∫ L(ω) max(0, n·ω) dω`.
    ///
    /// Tau bakes this environment into an equirectangular image and filters it through `PMREMGenerator`
    /// (`bakeStudioEnvironmentEquirect`); the l <= 4 projection below is the analytic counterpart used
    /// for the diffuse lobe. It is deterministic (fixed Fibonacci-sphere quadrature) and computed once
    /// at renderer start-up.
    pub fn irradiance_sh(&self) -> [f32; 25] {
        const SAMPLES: usize = 65_536;
        let mut l = [0.0_f64; 25];
        let weight = 4.0 * std::f64::consts::PI / SAMPLES as f64;
        let golden = std::f64::consts::PI * (3.0 - 5.0_f64.sqrt());
        for i in 0..SAMPLES {
            let y = 1.0 - (i as f64 + 0.5) / SAMPLES as f64 * 2.0;
            let radius = (1.0 - y * y).max(0.0).sqrt();
            let theta = golden * i as f64;
            let d = [(theta.cos() * radius) as f32, y as f32, (theta.sin() * radius) as f32];
            let radiance = self.radiance(d) as f64;
            let basis = sh_basis(d);
            for m in 0..25 {
                l[m] += radiance * basis[m] as f64;
            }
        }
        let mut out = [0.0_f32; 25];
        for m in 0..25 {
            out[m] = (l[m] * weight * SH_COSINE_BANDS[SH_BAND[m]] as f64) as f32;
        }
        out
    }

    /// Evaluate irradiance `E(n)` from coefficients produced by [`Self::irradiance_sh`].
    pub fn irradiance_from_sh(sh: &[f32; 25], normal: [f32; 3]) -> f32 {
        let basis = sh_basis(normal);
        (0..25).map(|m| sh[m] * basis[m]).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(v: [f32; 3]) -> [f32; 3] {
        normalize(v)
    }

    /// Reference values computed with a line-by-line Python port of Tau's TypeScript
    /// `resolveViewerEnvironmentCards` + `evaluateViewerStudioRadiance` in f64.
    #[test]
    fn softbox_radiance_matches_upstream_reference() {
        let env = StudioEnvironment::softbox();
        let cases: [(&str, [f32; 3], f32); 8] = [
            ("up", [0.0, 1.0, 0.0], 0.250000),
            ("down", [0.0, -1.0, 0.0], 2.970000),
            ("right", [1.0, 0.0, 0.0], 0.450000),
            ("key", dir([0.47, 0.574, 0.671]), 40.328014),
            ("fill", dir([0.925, 0.342, -0.163]), 6.395783),
            ("rim_left", dir([-0.47, 0.342, -0.814]), 10.395844),
            ("front", [0.0, 0.0, 1.0], 0.450000),
            ("oblique", dir([0.3, 0.8, 0.5]), 0.269265),
        ];
        for (name, d, expected) in cases {
            let got = env.radiance(d);
            let tolerance = (expected.abs() * 2e-4).max(2e-4);
            assert!(
                (got - expected).abs() <= tolerance,
                "{name}: got {got}, expected {expected}"
            );
        }
    }

    #[test]
    fn resolved_cards_match_upstream_frames() {
        let env = StudioEnvironment::softbox();
        assert_eq!(env.cards.len(), 7);
        let key = env.cards[0];
        let close = |a: f32, b: f32| (a - b).abs() < 2e-5;
        assert!(close(key.centre[0], 0.469855) && close(key.centre[1], 0.573823) && close(key.centre[2], 0.670793));
        assert!(close(key.right[0], 0.81906) && close(key.right[2], -0.573708));
        assert!(close(key.up[1], 0.818979));
        assert!(close(key.half_width, 0.176327) && close(key.half_height, 0.212557));
        assert!(close(key.corner, 0.035265) && close(key.cosine_reach, 0.963916));
        // The nadir card falls back to a +Z up vector.
        let nadir = env.cards[6];
        assert_eq!(nadir.centre, [0.0, -1.0, 0.0]);
        assert!(close(nadir.up[2], 1.0) && nadir.up[1].abs() < 1e-6);
    }

    #[test]
    fn invalid_cards_are_rejected() {
        let zero = SoftboxCard { direction: [0.0, 0.0, 0.0], size: [10.0, 10.0], radiance: 1.0, roundness: 0.0, feather_degrees: 0.0, roll_degrees: 0.0 };
        assert!(resolve_card(&zero).is_err());
        let huge = SoftboxCard { direction: [0.0, 1.0, 0.0], size: [200.0, 10.0], radiance: 1.0, roundness: 0.0, feather_degrees: 0.0, roll_degrees: 0.0 };
        assert!(resolve_card(&huge).is_err());
        assert!(resolve_cards(&vec![SOFTBOX_CARDS[0]; MAX_CARDS + 1]).is_err());
    }

    /// Direct hemisphere quadrature of `∫ L(ω) max(0, n·ω) dω` on a midpoint grid, independent of the
    /// Fibonacci-sphere set used by `irradiance_sh`.
    fn direct_irradiance(env: &StudioEnvironment, n: [f32; 3]) -> f32 {
        const AZIMUTH: usize = 720;
        const POLAR: usize = 360;
        let mut sum = 0.0_f64;
        for j in 0..POLAR {
            let cos_theta = -1.0 + 2.0 * (j as f64 + 0.5) / POLAR as f64;
            let sin_theta = (1.0 - cos_theta * cos_theta).sqrt();
            for i in 0..AZIMUTH {
                let phi = 2.0 * std::f64::consts::PI * (i as f64 + 0.5) / AZIMUTH as f64;
                let d = [
                    (sin_theta * phi.cos()) as f32,
                    cos_theta as f32,
                    (sin_theta * phi.sin()) as f32,
                ];
                let n_dot_l = d[0] * n[0] + d[1] * n[1] + d[2] * n[2];
                if n_dot_l > 0.0 {
                    sum += env.radiance(d) as f64
                        * n_dot_l as f64
                        * (2.0 * std::f64::consts::PI / AZIMUTH as f64)
                        * (2.0 / POLAR as f64);
                }
            }
        }
        sum as f32
    }

    #[test]
    fn irradiance_sh_matches_direct_quadrature() {
        let env = StudioEnvironment::softbox();
        let sh = env.irradiance_sh();
        let normals: [(&str, [f32; 3]); 8] = [
            ("+x", [1.0, 0.0, 0.0]),
            ("-x", [-1.0, 0.0, 0.0]),
            ("+y", [0.0, 1.0, 0.0]),
            ("-y", [0.0, -1.0, 0.0]),
            ("+z", [0.0, 0.0, 1.0]),
            ("-z", [0.0, 0.0, -1.0]),
            ("oblique", dir([0.3, 0.8, 0.5])),
            ("down-right", dir([0.6, -0.6, 0.53])),
        ];
        for (name, n) in normals {
            let approx = StudioEnvironment::irradiance_from_sh(&sh, n);
            let reference = direct_irradiance(&env, n);
            let tolerance = (reference.abs() * 0.035).max(0.03);
            assert!(
                (approx - reference).abs() <= tolerance,
                "{name}: sh {approx}, direct {reference} ({:.2}%)",
                (approx - reference).abs() / reference.abs().max(1e-6) * 100.0
            );
        }
    }

    #[test]
    fn sh_basis_is_orthonormal() {
        const AZIMUTH: usize = 128;
        const POLAR: usize = 64;
        let mut gram = [[0.0_f64; 25]; 25];
        for j in 0..POLAR {
            let cos_theta = -1.0 + 2.0 * (j as f64 + 0.5) / POLAR as f64;
            let sin_theta = (1.0 - cos_theta * cos_theta).sqrt();
            for i in 0..AZIMUTH {
                let phi = 2.0 * std::f64::consts::PI * (i as f64 + 0.5) / AZIMUTH as f64;
                let d = [(sin_theta * phi.cos()) as f32, cos_theta as f32, (sin_theta * phi.sin()) as f32];
                let y = sh_basis(d);
                let w = (2.0 * std::f64::consts::PI / AZIMUTH as f64) * (2.0 / POLAR as f64);
                for a in 0..25 {
                    for b in a..25 {
                        gram[a][b] += y[a] as f64 * y[b] as f64 * w;
                    }
                }
            }
        }
        for (a, row) in gram.iter().enumerate() {
            for (b, value) in row.iter().enumerate().skip(a) {
                let expected = if a == b { 1.0 } else { 0.0 };
                assert!((value - expected).abs() < 5e-3, "gram[{a}][{b}] = {value}");
            }
        }
    }

    #[test]
    fn cosine_convolution_factors_match_quadrature() {
        // ∫ max(0, ω·z) Y_lm(ω) dω = A_l · Y_lm(z) for every basis function.
        const AZIMUTH: usize = 128;
        const POLAR: usize = 64;
        let mut projected = [0.0_f64; 25];
        for j in 0..POLAR {
            let cos_theta = -1.0 + 2.0 * (j as f64 + 0.5) / POLAR as f64;
            let sin_theta = (1.0 - cos_theta * cos_theta).sqrt();
            for i in 0..AZIMUTH {
                let phi = 2.0 * std::f64::consts::PI * (i as f64 + 0.5) / AZIMUTH as f64;
                let d = [(sin_theta * phi.cos()) as f32, cos_theta as f32, (sin_theta * phi.sin()) as f32];
                let y = sh_basis(d);
                let w = (2.0 * std::f64::consts::PI / AZIMUTH as f64)
                    * (2.0 / POLAR as f64)
                    * (d[2].max(0.0) as f64);
                for m in 0..25 {
                    projected[m] += y[m] as f64 * w;
                }
            }
        }
        let at_z = sh_basis([0.0, 0.0, 1.0]);
        for m in 0..25 {
            let reference = at_z[m] as f64;
            if reference.abs() < 1e-6 {
                continue;
            }
            let factor = projected[m] / reference;
            let expected = SH_COSINE_BANDS[SH_BAND[m]] as f64;
            assert!((factor - expected).abs() < 0.02, "m={m}: factor {factor}, expected {expected}");
        }
    }
}
