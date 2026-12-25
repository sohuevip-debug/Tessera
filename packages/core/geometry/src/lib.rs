//! Kernel-neutral typed requests and preview geometry; an OCCT B-Rep is NOT reconstructed from triangles.
use serde::{Deserialize, Serialize};

/// Maximum nesting depth of composite shape specs (booleans, fillets, transforms).
pub const MAX_SHAPE_DEPTH: usize = 32;
/// Maximum number of points in a polygon profile / loft section.
pub const MAX_POLYGON_POINTS: usize = 10_000;
/// Maximum number of boolean operands in one node.
pub const MAX_BOOLEAN_OPERANDS: usize = 64;
/// Maximum number of selected edge/face indices in a dress-up operation.
pub const MAX_SELECTION_INDICES: usize = 1_024;

/// Tessellation (display mesh) quality, matching `cadrum::Tessellation` fields one-for-one.
///
/// Defaults are cadrum's scale-independent defaults: 0.4% relative chord deflection and 0.5 rad
/// angular deflection. Display tessellation never changes the exact B-Rep.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TessellationQuality {
    /// Linear (chord) deflection: absolute mm when `relative_linear` is false, otherwise a fraction
    /// of the local feature size.
    #[serde(default = "default_deflection_linear")]
    pub deflection_linear: f64,
    /// Angular deflection in radians.
    #[serde(default = "default_deflection_angular")]
    pub deflection_angular: f64,
    /// Interpret `deflection_linear` relative to each edge's bounding-box size.
    #[serde(default = "default_relative_linear")]
    pub relative_linear: bool,
}

fn default_deflection_linear() -> f64 { 0.004 }
fn default_deflection_angular() -> f64 { 0.5 }
fn default_relative_linear() -> bool { true }

impl Default for TessellationQuality {
    fn default() -> Self {
        Self {
            deflection_linear: default_deflection_linear(),
            deflection_angular: default_deflection_angular(),
            relative_linear: default_relative_linear(),
        }
    }
}

impl TessellationQuality {
    pub fn is_default(&self) -> bool { *self == Self::default() }

    pub fn validate(&self) -> Result<(), String> {
        if !self.deflection_linear.is_finite()
            || self.deflection_linear <= 0.0
            || self.deflection_linear > 1_000_000.0
            || (self.relative_linear && self.deflection_linear > 1.0)
        {
            return Err(if self.relative_linear {
                "Tessellation deflection_linear must be finite and in (0, 1] when relative_linear is true".into()
            } else {
                "Tessellation deflection_linear must be finite, positive, and <= 1,000,000 mm".into()
            });
        }
        if !self.deflection_angular.is_finite()
            || self.deflection_angular <= 0.0
            || self.deflection_angular > std::f64::consts::PI
        {
            return Err("Tessellation deflection_angular must be finite and in (0, pi] radians".into());
        }
        Ok(())
    }
}

/// Material of one B-Rep face for display: linear base colour plus PBR roughness/metalness.
///
/// Tau's face table defaults when a face has no authored material (`brep-table-wgsl.ts`
/// `tau_brep_color` / `tau_brep_surface`): linear grey 0.7, roughness 0.5, metalness 0.0.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceMaterial {
    /// Linear RGB.
    pub base_color: [f32; 3],
    pub roughness: f32,
    pub metalness: f32,
}

impl FaceMaterial {
    pub const DEFAULT: Self = Self {
        base_color: [0.7, 0.7, 0.7],
        roughness: 0.5,
        metalness: 0.0,
    };
}

impl Default for FaceMaterial {
    fn default() -> Self { Self::DEFAULT }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelDefinition {
    pub name: String,
    #[serde(default = "default_units")]
    pub units: String,
    pub shape: ShapeSpec,
    /// Display tessellation quality; omitted from JSON when it equals cadrum's default.
    #[serde(default, skip_serializing_if = "TessellationQuality::is_default")]
    pub tessellation: TessellationQuality,
}

fn default_units() -> String { "mm".to_owned() }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ShapeSpec {
    Box { length: f64, width: f64, height: f64 },
    Cylinder { radius: f64, height: f64 },
    Sphere { radius: f64 },
    /// `bottom_radius` and `top_radius` may be zero individually, but not both.
    Cone { bottom_radius: f64, top_radius: f64, height: f64 },
    /// Closed polygon on the XY plane, extruded along +Z by `height`.
    Extrude { points: Vec<[f64; 2]>, height: f64 },
    /// Closed profile `[radius, z]` on the XZ half-plane (`radius >= 0`), revolved about the Z axis.
    Revolve { points: Vec<[f64; 2]>, angle_degrees: f64 },
    Union { shapes: Vec<ShapeSpec> },
    Difference { base: Box<ShapeSpec>, tools: Vec<ShapeSpec> },
    Intersection { shapes: Vec<ShapeSpec> },
    /// Round the listed edges (ordinal in the base solid's `iter_edge()` order).
    Fillet { base: Box<ShapeSpec>, radius: f64, edge_indices: Vec<u32> },
    /// Bevel the listed edges (ordinal in the base solid's `iter_edge()` order).
    Chamfer { base: Box<ShapeSpec>, distance: f64, edge_indices: Vec<u32> },
    /// Hollow the base solid, leaving the listed faces open (ordinal in `iter_face()` order).
    Shell { base: Box<ShapeSpec>, thickness: f64, face_indices: Vec<u32> },
    Translate { base: Box<ShapeSpec>, offset: [f64; 3] },
    Mirror { base: Box<ShapeSpec>, plane_origin: [f64; 3], plane_normal: [f64; 3] },
    /// Loft through closed 3D polygons in order.
    Loft { sections: Vec<Vec<[f64; 3]>>, ruled: bool },
    /// Sweep a closed XY polygon along a 3D polyline spine with a fixed frame.
    Sweep { profile: Vec<[f64; 2]>, spine: Vec<[f64; 3]> },
    /// Torus about the Z axis: `major_radius` is the ring radius, `minor_radius` the tube radius.
    Torus { major_radius: f64, minor_radius: f64 },
    /// Rotate the base solid about an arbitrary axis (degrees, right-handed).
    Rotate { base: Box<ShapeSpec>, axis_origin: [f64; 3], axis_direction: [f64; 3], angle_degrees: f64 },
    /// Uniformly scale the base solid about `center` by a positive factor.
    Scale { base: Box<ShapeSpec>, center: [f64; 3], factor: f64 },
}

impl ModelDefinition {
    pub fn starter() -> Self {
        Self {
            name: "Mounting blank".into(),
            units: "mm".into(),
            shape: ShapeSpec::Box { length: 100.0, width: 60.0, height: 12.0 },
            tessellation: TessellationQuality::default(),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("Model name must not be empty".into());
        }
        if self.units != "mm" {
            return Err("Only millimeters are currently supported".into());
        }
        self.tessellation.validate()?;
        validate_spec(&self.shape, 0)
    }

    /// Stable content hash (FNV-1a 64) used as the document cache key.
    pub fn fingerprint(&self) -> u64 {
        let mut state = 0xcbf2_9ce4_8422_2325_u64;
        fnv(self.name.as_bytes(), &mut state);
        fnv(&[0], &mut state);
        fnv(self.units.as_bytes(), &mut state);
        fnv(&[0], &mut state);
        fnv_f64(self.tessellation.deflection_linear, &mut state);
        fnv_f64(self.tessellation.deflection_angular, &mut state);
        fnv(&[u8::from(self.tessellation.relative_linear)], &mut state);
        self.shape.fingerprint_into(&mut state);
        state
    }
}

fn fnv(bytes: &[u8], state: &mut u64) {
    for &byte in bytes {
        *state ^= byte as u64;
        *state = state.wrapping_mul(0x0000_0100_0000_01b3);
    }
}
fn fnv_u64(value: u64, state: &mut u64) { fnv(&value.to_le_bytes(), state); }
fn fnv_f64(value: f64, state: &mut u64) { fnv(&value.to_bits().to_le_bytes(), state); }

impl ShapeSpec {
    fn fingerprint_into(&self, state: &mut u64) {
        match self {
            ShapeSpec::Box { length, width, height } => {
                fnv(&[1], state);
                fnv_f64(*length, state);
                fnv_f64(*width, state);
                fnv_f64(*height, state);
            }
            ShapeSpec::Cylinder { radius, height } => {
                fnv(&[2], state);
                fnv_f64(*radius, state);
                fnv_f64(*height, state);
            }
            ShapeSpec::Sphere { radius } => {
                fnv(&[3], state);
                fnv_f64(*radius, state);
            }
            ShapeSpec::Cone { bottom_radius, top_radius, height } => {
                fnv(&[4], state);
                fnv_f64(*bottom_radius, state);
                fnv_f64(*top_radius, state);
                fnv_f64(*height, state);
            }
            ShapeSpec::Extrude { points, height } => {
                fnv(&[5], state);
                fnv_u64(points.len() as u64, state);
                for p in points {
                    fnv_f64(p[0], state);
                    fnv_f64(p[1], state);
                }
                fnv_f64(*height, state);
            }
            ShapeSpec::Revolve { points, angle_degrees } => {
                fnv(&[6], state);
                fnv_u64(points.len() as u64, state);
                for p in points {
                    fnv_f64(p[0], state);
                    fnv_f64(p[1], state);
                }
                fnv_f64(*angle_degrees, state);
            }
            ShapeSpec::Union { shapes } => {
                fnv(&[7], state);
                fingerprint_list(shapes, state);
            }
            ShapeSpec::Difference { base, tools } => {
                fnv(&[8], state);
                base.fingerprint_into(state);
                fingerprint_list(tools, state);
            }
            ShapeSpec::Intersection { shapes } => {
                fnv(&[9], state);
                fingerprint_list(shapes, state);
            }
            ShapeSpec::Fillet { base, radius, edge_indices } => {
                fnv(&[10], state);
                base.fingerprint_into(state);
                fnv_f64(*radius, state);
                fingerprint_u32s(edge_indices, state);
            }
            ShapeSpec::Chamfer { base, distance, edge_indices } => {
                fnv(&[11], state);
                base.fingerprint_into(state);
                fnv_f64(*distance, state);
                fingerprint_u32s(edge_indices, state);
            }
            ShapeSpec::Shell { base, thickness, face_indices } => {
                fnv(&[12], state);
                base.fingerprint_into(state);
                fnv_f64(*thickness, state);
                fingerprint_u32s(face_indices, state);
            }
            ShapeSpec::Translate { base, offset } => {
                fnv(&[13], state);
                base.fingerprint_into(state);
                for v in offset {
                    fnv_f64(*v, state);
                }
            }
            ShapeSpec::Mirror { base, plane_origin, plane_normal } => {
                fnv(&[14], state);
                base.fingerprint_into(state);
                for v in plane_origin.iter().chain(plane_normal) {
                    fnv_f64(*v, state);
                }
            }
            ShapeSpec::Loft { sections, ruled } => {
                fnv(&[15], state);
                fnv(&[u8::from(*ruled)], state);
                fnv_u64(sections.len() as u64, state);
                for section in sections {
                    fnv_u64(section.len() as u64, state);
                    for p in section {
                        for v in p {
                            fnv_f64(*v, state);
                        }
                    }
                }
            }
            ShapeSpec::Sweep { profile, spine } => {
                fnv(&[16], state);
                fnv_u64(profile.len() as u64, state);
                for p in profile {
                    fnv_f64(p[0], state);
                    fnv_f64(p[1], state);
                }
                fnv_u64(spine.len() as u64, state);
                for p in spine {
                    for v in p {
                        fnv_f64(*v, state);
                    }
                }
            }
            ShapeSpec::Torus { major_radius, minor_radius } => {
                fnv(&[17], state);
                fnv_f64(*major_radius, state);
                fnv_f64(*minor_radius, state);
            }
            ShapeSpec::Rotate { base, axis_origin, axis_direction, angle_degrees } => {
                fnv(&[18], state);
                base.fingerprint_into(state);
                for v in axis_origin.iter().chain(axis_direction) {
                    fnv_f64(*v, state);
                }
                fnv_f64(*angle_degrees, state);
            }
            ShapeSpec::Scale { base, center, factor } => {
                fnv(&[19], state);
                base.fingerprint_into(state);
                for v in center {
                    fnv_f64(*v, state);
                }
                fnv_f64(*factor, state);
            }
        }
    }

    /// Resolve a dotted binding path to a scalar dimension, e.g. `width`, `base.radius`,
    /// `shapes.0.height` or `tools.1.distance`.
    pub fn dimension_mut(&mut self, path: &str) -> Option<&mut f64> {
        let (head, rest) = match path.split_once('.') {
            Some((head, rest)) => (head, Some(rest)),
            None => (path, None),
        };
        match self {
            ShapeSpec::Box { length, width, height } => match (head, rest) {
                ("length", None) => Some(length),
                ("width", None) => Some(width),
                ("height", None) => Some(height),
                _ => None,
            },
            ShapeSpec::Cylinder { radius, height } => match (head, rest) {
                ("radius", None) => Some(radius),
                ("height", None) => Some(height),
                _ => None,
            },
            ShapeSpec::Sphere { radius } => (head == "radius" && rest.is_none()).then_some(radius),
            ShapeSpec::Cone { bottom_radius, top_radius, height } => match (head, rest) {
                ("bottom_radius", None) => Some(bottom_radius),
                ("top_radius", None) => Some(top_radius),
                ("height", None) => Some(height),
                _ => None,
            },
            ShapeSpec::Extrude { height, .. } => (head == "height" && rest.is_none()).then_some(height),
            ShapeSpec::Revolve { angle_degrees, .. } => {
                (head == "angle_degrees" && rest.is_none()).then_some(angle_degrees)
            }
            ShapeSpec::Union { shapes } | ShapeSpec::Intersection { shapes } => match rest {
                Some(tail) if head == "shapes" => indexed_dimension_mut(shapes, tail),
                _ => None,
            },
            ShapeSpec::Difference { base, tools } => match (head, rest) {
                ("base", Some(tail)) => base.dimension_mut(tail),
                ("tools", Some(tail)) => indexed_dimension_mut(tools, tail),
                _ => None,
            },
            ShapeSpec::Fillet { base, radius, .. } => match (head, rest) {
                ("radius", None) => Some(radius),
                ("base", Some(tail)) => base.dimension_mut(tail),
                _ => None,
            },
            ShapeSpec::Chamfer { base, distance, .. } => match (head, rest) {
                ("distance", None) => Some(distance),
                ("base", Some(tail)) => base.dimension_mut(tail),
                _ => None,
            },
            ShapeSpec::Shell { base, thickness, .. } => match (head, rest) {
                ("thickness", None) => Some(thickness),
                ("base", Some(tail)) => base.dimension_mut(tail),
                _ => None,
            },
            ShapeSpec::Translate { base, .. } | ShapeSpec::Mirror { base, .. } => match (head, rest) {
                ("base", Some(tail)) => base.dimension_mut(tail),
                _ => None,
            },
            ShapeSpec::Torus { major_radius, minor_radius } => match (head, rest) {
                ("major_radius", None) => Some(major_radius),
                ("minor_radius", None) => Some(minor_radius),
                _ => None,
            },
            ShapeSpec::Rotate { base, .. } | ShapeSpec::Scale { base, .. } => match (head, rest) {
                ("base", Some(tail)) => base.dimension_mut(tail),
                _ => None,
            },
            ShapeSpec::Loft { .. } | ShapeSpec::Sweep { .. } => None,
        }
    }
}

fn indexed_dimension_mut<'a>(list: &'a mut [ShapeSpec], rest: &str) -> Option<&'a mut f64> {
    let (index, tail) = rest.split_once('.')?;
    let index: usize = index.parse().ok()?;
    list.get_mut(index)?.dimension_mut(tail)
}

fn fingerprint_list(list: &[ShapeSpec], state: &mut u64) {
    fnv_u64(list.len() as u64, state);
    for spec in list {
        spec.fingerprint_into(state);
    }
}
fn fingerprint_u32s(values: &[u32], state: &mut u64) {
    fnv_u64(values.len() as u64, state);
    for v in values {
        fnv_u64(u64::from(*v), state);
    }
}

fn validate_dimensions(label: &str, values: &[f64]) -> Result<(), String> {
    if values.iter().any(|v| !v.is_finite() || *v <= 0.0 || *v > 1_000_000.0) {
        return Err(format!("{label} must be finite, positive, and <= 1,000,000 mm"));
    }
    Ok(())
}

fn validate_finite_3(label: &str, point: [f64; 3]) -> Result<(), String> {
    if point.iter().any(|v| !v.is_finite() || v.abs() > 1_000_000.0) {
        return Err(format!("{label} coordinates must be finite and within +/- 1,000,000 mm"));
    }
    Ok(())
}

fn validate_polygon_2d(label: &str, points: &[[f64; 2]]) -> Result<(), String> {
    if !(3..=MAX_POLYGON_POINTS).contains(&points.len()) {
        return Err(format!("{label} requires 3 to {MAX_POLYGON_POINTS} points"));
    }
    if points.iter().flatten().any(|v| !v.is_finite() || v.abs() > 1_000_000.0) {
        return Err(format!("{label} coordinates must be finite and within +/- 1,000,000 mm"));
    }
    let n = points.len();
    for i in 0..n {
        let a = points[i];
        let b = points[(i + 1) % n];
        if (a[0] - b[0]).abs() <= 1e-9 && (a[1] - b[1]).abs() <= 1e-9 {
            return Err(format!("{label} has a zero-length edge"));
        }
    }
    // Shoelace area: reject degenerate (collinear) profiles before they reach the kernel.
    let mut area = 0.0;
    for i in 0..n {
        let a = points[i];
        let b = points[(i + 1) % n];
        area += a[0] * b[1] - b[0] * a[1];
    }
    if area.abs() <= 1e-9 {
        return Err(format!("{label} has zero area"));
    }
    Ok(())
}

fn validate_polygon_3d(label: &str, points: &[[f64; 3]]) -> Result<(), String> {
    if !(3..=MAX_POLYGON_POINTS).contains(&points.len()) {
        return Err(format!("{label} requires 3 to {MAX_POLYGON_POINTS} points"));
    }
    if points.iter().flatten().any(|v| !v.is_finite() || v.abs() > 1_000_000.0) {
        return Err(format!("{label} coordinates must be finite and within +/- 1,000,000 mm"));
    }
    let n = points.len();
    for i in 0..n {
        let a = points[i];
        let b = points[(i + 1) % n];
        if (a[0] - b[0]).abs() <= 1e-9 && (a[1] - b[1]).abs() <= 1e-9 && (a[2] - b[2]).abs() <= 1e-9 {
            return Err(format!("{label} has a zero-length edge"));
        }
    }
    Ok(())
}

fn validate_indices(label: &str, indices: &[u32]) -> Result<(), String> {
    if indices.is_empty() {
        return Err(format!("{label} must not be empty"));
    }
    if indices.len() > MAX_SELECTION_INDICES {
        return Err(format!("{label} is limited to {MAX_SELECTION_INDICES} indices"));
    }
    Ok(())
}

fn validate_spec(spec: &ShapeSpec, depth: usize) -> Result<(), String> {
    if depth > MAX_SHAPE_DEPTH {
        return Err("Model nesting is too deep".into());
    }
    match spec {
        ShapeSpec::Box { length, width, height } => validate_dimensions("Box dimensions", &[*length, *width, *height]),
        ShapeSpec::Cylinder { radius, height } => validate_dimensions("Cylinder dimensions", &[*radius, *height]),
        ShapeSpec::Sphere { radius } => validate_dimensions("Sphere radius", &[*radius]),
        ShapeSpec::Cone { bottom_radius, top_radius, height } => {
            validate_dimensions("Cone height", &[*height])?;
            let largest = bottom_radius.max(*top_radius);
            if !bottom_radius.is_finite()
                || !top_radius.is_finite()
                || *bottom_radius < 0.0
                || *top_radius < 0.0
                || largest <= 0.0
                || largest > 1_000_000.0
            {
                return Err("Cone radii must be finite, non-negative, not both zero, and <= 1,000,000 mm".into());
            }
            Ok(())
        }
        ShapeSpec::Extrude { points, height } => {
            validate_dimensions("Extrude height", &[*height])?;
            validate_polygon_2d("Extrude profile", points)
        }
        ShapeSpec::Revolve { points, angle_degrees } => {
            if !angle_degrees.is_finite() || *angle_degrees <= 0.0 || *angle_degrees > 360.0 {
                return Err("Revolve angle must be in (0, 360] degrees".into());
            }
            validate_polygon_2d("Revolve profile", points)?;
            if points.iter().any(|p| p[0] < 0.0) {
                return Err("Revolve profile radii must be non-negative".into());
            }
            if points.iter().all(|p| p[0] == 0.0) {
                return Err("Revolve profile must not lie entirely on the axis".into());
            }
            Ok(())
        }
        ShapeSpec::Union { shapes } | ShapeSpec::Intersection { shapes } => {
            if shapes.len() < 2 {
                return Err("Boolean requires at least two shapes".into());
            }
            if shapes.len() > MAX_BOOLEAN_OPERANDS {
                return Err(format!("Boolean operand count is limited to {MAX_BOOLEAN_OPERANDS}"));
            }
            shapes.iter().try_for_each(|shape| validate_spec(shape, depth + 1))
        }
        ShapeSpec::Difference { base, tools } => {
            if tools.is_empty() {
                return Err("Difference requires at least one tool".into());
            }
            if tools.len() > MAX_BOOLEAN_OPERANDS {
                return Err(format!("Boolean operand count is limited to {MAX_BOOLEAN_OPERANDS}"));
            }
            validate_spec(base, depth + 1)?;
            tools.iter().try_for_each(|shape| validate_spec(shape, depth + 1))
        }
        ShapeSpec::Fillet { base, radius, edge_indices } => {
            validate_dimensions("Fillet radius", &[*radius])?;
            validate_indices("Fillet edge_indices", edge_indices)?;
            validate_spec(base, depth + 1)
        }
        ShapeSpec::Chamfer { base, distance, edge_indices } => {
            validate_dimensions("Chamfer distance", &[*distance])?;
            validate_indices("Chamfer edge_indices", edge_indices)?;
            validate_spec(base, depth + 1)
        }
        ShapeSpec::Shell { base, thickness, face_indices } => {
            if !thickness.is_finite() || thickness.abs() <= 1e-9 || thickness.abs() > 1_000_000.0 {
                return Err("Shell thickness must be finite and non-zero".into());
            }
            validate_indices("Shell face_indices", face_indices)?;
            validate_spec(base, depth + 1)
        }
        ShapeSpec::Translate { base, offset } => {
            validate_finite_3("Translate offset", *offset)?;
            validate_spec(base, depth + 1)
        }
        ShapeSpec::Mirror { base, plane_origin, plane_normal } => {
            validate_finite_3("Mirror plane_origin", *plane_origin)?;
            validate_finite_3("Mirror plane_normal", *plane_normal)?;
            let length = (plane_normal[0] * plane_normal[0]
                + plane_normal[1] * plane_normal[1]
                + plane_normal[2] * plane_normal[2])
                .sqrt();
            if !length.is_finite() || length <= 1e-9 {
                return Err("Mirror plane normal must be a non-zero finite vector".into());
            }
            validate_spec(base, depth + 1)
        }
        ShapeSpec::Loft { sections, .. } => {
            if !(2..=MAX_BOOLEAN_OPERANDS).contains(&sections.len()) {
                return Err(format!("Loft requires 2 to {MAX_BOOLEAN_OPERANDS} sections"));
            }
            sections.iter().try_for_each(|section| validate_polygon_3d("Loft section", section))
        }
        ShapeSpec::Sweep { profile, spine } => {
            validate_polygon_2d("Sweep profile", profile)?;
            if !(2..=MAX_POLYGON_POINTS).contains(&spine.len()) {
                return Err(format!("Sweep spine requires 2 to {MAX_POLYGON_POINTS} points"));
            }
            if spine.iter().flatten().any(|v| !v.is_finite() || v.abs() > 1_000_000.0) {
                return Err("Sweep spine coordinates must be finite and within +/- 1,000,000 mm".into());
            }
            for pair in spine.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                if (a[0] - b[0]).abs() <= 1e-9 && (a[1] - b[1]).abs() <= 1e-9 && (a[2] - b[2]).abs() <= 1e-9 {
                    return Err("Sweep spine has a zero-length segment".into());
                }
            }
            Ok(())
        }
        ShapeSpec::Torus { major_radius, minor_radius } => {
            validate_dimensions("Torus radii", &[*major_radius, *minor_radius])?;
            if minor_radius >= major_radius {
                return Err("Torus minor_radius must be smaller than major_radius".into());
            }
            Ok(())
        }
        ShapeSpec::Rotate { base, axis_origin, axis_direction, angle_degrees } => {
            validate_finite_3("Rotate axis_origin", *axis_origin)?;
            validate_finite_3("Rotate axis_direction", *axis_direction)?;
            let length = (axis_direction[0] * axis_direction[0]
                + axis_direction[1] * axis_direction[1]
                + axis_direction[2] * axis_direction[2])
                .sqrt();
            if !length.is_finite() || length <= 1e-9 {
                return Err("Rotate axis_direction must be a non-zero finite vector".into());
            }
            if !angle_degrees.is_finite() || angle_degrees.abs() <= 1e-9 || angle_degrees.abs() > 360.0 {
                return Err("Rotate angle_degrees must be non-zero and within +/-360 degrees".into());
            }
            validate_spec(base, depth + 1)
        }
        ShapeSpec::Scale { base, center, factor } => {
            validate_finite_3("Scale center", *center)?;
            if !factor.is_finite() || *factor <= 0.0 || *factor > 1_000.0 {
                return Err("Scale factor must be finite and in (0, 1000]".into());
            }
            validate_spec(base, depth + 1)
        }
    }
}

/// CPU-side cache for visualization. Geometry validity comes from the original B-Rep.
#[derive(Debug, Clone, Default)]
pub struct PreviewMesh {
    pub vertices: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub face_ids: Vec<u64>,
    /// Per-face material table for faces with an authored colour (from the kernel's colormap).
    /// Faces absent from the table use [`FaceMaterial::DEFAULT`].
    pub face_materials: std::collections::BTreeMap<u64, FaceMaterial>,
    /// None separates two OCCT topological edge polylines.
    pub edges: Vec<Option<[f32; 3]>>,
    /// Per-solid wire streams and exact face membership.
    pub solid_wires: Vec<SolidWire>,
    pub volume_mm3: f64,
    pub solid_id: u64,
}

#[derive(Debug,Clone,Default)]
pub struct SolidWire {pub face_ids:Vec<u64>,pub points:Vec<Option<[f32;3]>>}

impl PreviewMesh {
    pub fn validate(&self) -> Result<(), String> {
        if self.vertices.is_empty() || self.indices.is_empty() {
            return Err("B-Rep tessellation produced an empty mesh".into());
        }
        if self.normals.len() != self.vertices.len()
            || self.indices.len() % 3 != 0
            || self.face_ids.len() != self.indices.len() / 3
        {
            return Err("B-Rep mesh streams are inconsistent".into());
        }
        if self.indices.iter().any(|&i| i as usize >= self.vertices.len())
            || self.vertices.iter().flatten().any(|x| !x.is_finite())
            || self.normals.iter().flatten().any(|x| !x.is_finite())
        {
            return Err("B-Rep mesh contains invalid vertex, normal, or index data".into());
        }
        if !self.volume_mm3.is_finite() || self.volume_mm3 <= 0.0 {
            return Err("OCCT returned invalid solid volume".into());
        }
        for (face, material) in &self.face_materials {
            if !self.face_ids.contains(face) {
                return Err(format!("Face material references face {face} which is not in the mesh"));
            }
            let valid_color = material.base_color.iter().all(|c| c.is_finite() && (0.0..=1.0).contains(c));
            let valid_pbr = material.roughness.is_finite()
                && (0.0..=1.0).contains(&material.roughness)
                && material.metalness.is_finite()
                && (0.0..=1.0).contains(&material.metalness);
            if !valid_color || !valid_pbr {
                return Err(format!("Face material for face {face} is out of range"));
            }
        }
        Ok(())
    }

    /// Material for a face, falling back to Tau's default grey when none is authored.
    pub fn material(&self, face: u64) -> FaceMaterial {
        self.face_materials.get(&face).copied().unwrap_or(FaceMaterial::DEFAULT)
    }

    /// Writes a binary STL of the tessellated triangles (display mesh, not the exact B-Rep).
    ///
    /// Layout: 80-byte header, `u32` triangle count, then per triangle the unit face normal, three
    /// vertices and a zero `u16` attribute, all little-endian. Normals are recomputed from the
    /// triangle winding so the file is independent of vertex normals.
    pub fn write_stl_binary(&self, writer: &mut impl std::io::Write) -> Result<(), String> {
        if self.vertices.is_empty() || self.indices.len() % 3 != 0 {
            return Err("Mesh has no triangles to export".into());
        }
        if self.indices.iter().any(|&i| i as usize >= self.vertices.len()) {
            return Err("Mesh indices are out of range".into());
        }
        let count = u32::try_from(self.indices.len() / 3).map_err(|_| "Mesh has too many triangles for STL".to_string())?;
        let mut header = [0u8; 80];
        let label = b"Tessera binary STL (display tessellation)";
        header[..label.len()].copy_from_slice(label);
        writer.write_all(&header).map_err(|e| e.to_string())?;
        writer.write_all(&count.to_le_bytes()).map_err(|e| e.to_string())?;
        for triangle in self.indices.chunks_exact(3) {
            let a = self.vertices[triangle[0] as usize];
            let b = self.vertices[triangle[1] as usize];
            let c = self.vertices[triangle[2] as usize];
            let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let cross = [ab[1] * ac[2] - ab[2] * ac[1], ab[2] * ac[0] - ab[0] * ac[2], ab[0] * ac[1] - ab[1] * ac[0]];
            let length = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
            let normal = if length > 0.0 { [cross[0] / length, cross[1] / length, cross[2] / length] } else { [0.0; 3] };
            for value in normal.into_iter().chain(a).chain(b).chain(c) {
                writer.write_all(&value.to_le_bytes()).map_err(|e| e.to_string())?;
            }
            writer.write_all(&0u16.to_le_bytes()).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> Vec<[f64; 2]> {
        vec![[0.0, 0.0], [10.0, 0.0], [10.0, 20.0], [0.0, 20.0]]
    }

    #[test]
    fn starter_is_valid() { ModelDefinition::starter().validate().unwrap(); }

    #[test]
    fn nonfinite_dimensions_are_rejected() {
        let mut d = ModelDefinition::starter();
        d.shape = ShapeSpec::Cylinder { radius: f64::NAN, height: 3.0 };
        assert!(d.validate().is_err());
    }

    #[test]
    fn unknown_units_are_rejected() {
        let mut d = ModelDefinition::starter();
        d.units = "inch".into();
        assert!(d.validate().is_err());
    }

    #[test]
    fn composite_shapes_validate() {
        let union = ShapeSpec::Union {
            shapes: vec![
                ShapeSpec::Box { length: 10.0, width: 10.0, height: 10.0 },
                ShapeSpec::Translate {
                    base: Box::new(ShapeSpec::Box { length: 10.0, width: 10.0, height: 10.0 }),
                    offset: [5.0, 0.0, 0.0],
                },
            ],
        };
        assert!(validate_spec(&union, 0).is_ok());
        assert!(validate_spec(&ShapeSpec::Extrude { points: square(), height: 5.0 }, 0).is_ok());
        assert!(validate_spec(&ShapeSpec::Extrude { points: vec![[0.0, 0.0], [1.0, 0.0]], height: 5.0 }, 0).is_err());
        // Collinear profile has zero area.
        assert!(validate_spec(&ShapeSpec::Extrude { points: vec![[0.0, 0.0], [1.0, 0.0], [2.0, 0.0]], height: 5.0 }, 0).is_err());
        assert!(validate_spec(&ShapeSpec::Cone { bottom_radius: 0.0, top_radius: 0.0, height: 2.0 }, 0).is_err());
        assert!(validate_spec(&ShapeSpec::Cone { bottom_radius: 2.0, top_radius: 0.0, height: 2.0 }, 0).is_ok());
        assert!(validate_spec(&ShapeSpec::Revolve { points: square(), angle_degrees: 361.0 }, 0).is_err());
        assert!(validate_spec(&ShapeSpec::Revolve { points: vec![[-1.0, 0.0], [1.0, 0.0], [1.0, 1.0]], angle_degrees: 90.0 }, 0).is_err());
        assert!(validate_spec(&ShapeSpec::Union { shapes: vec![ShapeSpec::Sphere { radius: 1.0 }] }, 0).is_err());
        assert!(validate_spec(&ShapeSpec::Fillet { base: Box::new(ShapeSpec::Sphere { radius: 1.0 }), radius: 0.5, edge_indices: vec![] }, 0).is_err());
        assert!(validate_spec(&ShapeSpec::Mirror { base: Box::new(ShapeSpec::Sphere { radius: 1.0 }), plane_origin: [0.0; 3], plane_normal: [0.0; 3] }, 0).is_err());
        assert!(validate_spec(&ShapeSpec::Loft { sections: vec![square().into_iter().map(|p| [p[0], p[1], 0.0]).collect()], ruled: false }, 0).is_err());
        assert!(validate_spec(&ShapeSpec::Sweep { profile: square(), spine: vec![[0.0; 3], [0.0, 0.0, 1.0]] }, 0).is_ok());
    }

    #[test]
    fn nesting_depth_is_bounded() {
        let mut spec = ShapeSpec::Sphere { radius: 1.0 };
        for _ in 0..=MAX_SHAPE_DEPTH {
            spec = ShapeSpec::Translate { base: Box::new(spec), offset: [1.0, 0.0, 0.0] };
        }
        let err = validate_spec(&spec, 0).unwrap_err();
        assert!(err.contains("too deep"), "{err}");
    }

    #[test]
    fn fingerprint_tracks_content() {
        let base = ModelDefinition::starter();
        let same = base.clone();
        assert_eq!(base.fingerprint(), same.fingerprint());
        let mut changed = base.clone();
        changed.shape = ShapeSpec::Box { length: 100.0, width: 60.0, height: 12.5 };
        assert_ne!(base.fingerprint(), changed.fingerprint());
        let mut renamed = base.clone();
        renamed.name = "Other".into();
        assert_ne!(base.fingerprint(), renamed.fingerprint());
    }

    #[test]
    fn tessellation_quality_validates_and_is_fingerprinted() {
        let base = ModelDefinition::starter();
        assert_eq!(base.tessellation, TessellationQuality::default());
        assert_eq!(base.tessellation.deflection_linear, 0.004);
        assert_eq!(base.tessellation.deflection_angular, 0.5);
        assert!(base.tessellation.relative_linear);
        // Default quality is omitted from JSON so existing projects keep their shape.
        let json = serde_json::to_string(&base).unwrap();
        assert!(!json.contains("tessellation"), "{json}");
        let parsed: ModelDefinition = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, base);

        let mut fine = base.clone();
        fine.tessellation = TessellationQuality { deflection_linear: 0.001, deflection_angular: 0.2, relative_linear: true };
        fine.validate().unwrap();
        assert_ne!(base.fingerprint(), fine.fingerprint());
        let roundtrip: ModelDefinition = serde_json::from_str(&serde_json::to_string(&fine).unwrap()).unwrap();
        assert_eq!(roundtrip.tessellation, fine.tessellation);

        let mut bad = base.clone();
        bad.tessellation.deflection_linear = 0.0;
        assert!(bad.validate().unwrap_err().contains("deflection_linear"));
        bad.tessellation.deflection_linear = 2.0;
        assert!(bad.validate().unwrap_err().contains("relative_linear"));
        bad.tessellation.relative_linear = false;
        bad.validate().unwrap();
        bad.tessellation.deflection_angular = f64::NAN;
        assert!(bad.validate().unwrap_err().contains("deflection_angular"));
        bad.tessellation.deflection_angular = 3.5;
        assert!(bad.validate().is_err());
    }

    #[test]
    fn preview_mesh_validates_material_table() {
        let mut mesh = PreviewMesh {
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            face_ids: vec![7],
            face_materials: Default::default(),
            edges: vec![],
            solid_wires: vec![],
            volume_mm3: 1.0,
            solid_id: 1,
        };
        mesh.validate().unwrap();
        assert_eq!(mesh.material(7), FaceMaterial::DEFAULT);
        assert_eq!(FaceMaterial::DEFAULT.base_color, [0.7, 0.7, 0.7]);
        assert_eq!(FaceMaterial::DEFAULT.roughness, 0.5);
        assert_eq!(FaceMaterial::DEFAULT.metalness, 0.0);

        mesh.face_materials.insert(7, FaceMaterial { base_color: [1.0, 0.0, 0.0], roughness: 0.25, metalness: 0.8 });
        mesh.validate().unwrap();
        assert_eq!(mesh.material(7).base_color, [1.0, 0.0, 0.0]);

        mesh.face_materials.insert(7, FaceMaterial { base_color: [1.5, 0.0, 0.0], roughness: 0.25, metalness: 0.0 });
        assert!(mesh.validate().is_err());
        mesh.face_materials.insert(7, FaceMaterial { base_color: [0.5; 3], roughness: 1.5, metalness: 0.0 });
        assert!(mesh.validate().is_err());
        mesh.face_materials.clear();
        mesh.face_materials.insert(99, FaceMaterial::DEFAULT);
        assert!(mesh.validate().unwrap_err().contains("not in the mesh"));
    }

    #[test]
    fn dimension_paths_resolve_nested_fields() {
        let mut spec = ShapeSpec::Union {
            shapes: vec![
                ShapeSpec::Box { length: 10.0, width: 20.0, height: 30.0 },
                ShapeSpec::Fillet {
                    base: Box::new(ShapeSpec::Sphere { radius: 4.0 }),
                    radius: 1.0,
                    edge_indices: vec![0],
                },
            ],
        };
        *spec.dimension_mut("shapes.0.height").unwrap() = 99.0;
        *spec.dimension_mut("shapes.1.base.radius").unwrap() = 8.0;
        *spec.dimension_mut("shapes.1.radius").unwrap() = 2.0;
        assert!(spec.dimension_mut("shapes.0.radius").is_none());
        assert!(spec.dimension_mut("shapes.9.height").is_none());
        assert!(spec.dimension_mut("missing").is_none());
        let ShapeSpec::Union { shapes } = spec else { unreachable!() };
        assert!(matches!(shapes[0], ShapeSpec::Box { height: 99.0, .. }));
        assert!(matches!(&shapes[1], ShapeSpec::Fillet { radius, base, .. }
            if *radius == 2.0 && matches!(**base, ShapeSpec::Sphere { radius: 8.0 })));
    }
    #[test]
    fn torus_rotate_scale_validate_and_fingerprint() {
        let torus = ShapeSpec::Torus { major_radius: 10.0, minor_radius: 2.0 };
        assert!(validate_spec(&torus, 0).is_ok());
        assert!(validate_spec(&ShapeSpec::Torus { major_radius: 2.0, minor_radius: 2.0 }, 0).is_err());
        assert!(validate_spec(&ShapeSpec::Torus { major_radius: 10.0, minor_radius: -1.0 }, 0).is_err());
        let rotate = ShapeSpec::Rotate {
            base: Box::new(ShapeSpec::Box { length: 10.0, width: 10.0, height: 10.0 }),
            axis_origin: [0.0; 3],
            axis_direction: [0.0, 0.0, 1.0],
            angle_degrees: 45.0,
        };
        assert!(validate_spec(&rotate, 0).is_ok());
        assert!(validate_spec(&ShapeSpec::Rotate { base: Box::new(ShapeSpec::Sphere { radius: 1.0 }), axis_origin: [0.0; 3], axis_direction: [0.0; 3], angle_degrees: 45.0 }, 0).is_err());
        assert!(validate_spec(&ShapeSpec::Rotate { base: Box::new(ShapeSpec::Sphere { radius: 1.0 }), axis_origin: [0.0; 3], axis_direction: [0.0, 0.0, 1.0], angle_degrees: 0.0 }, 0).is_err());
        let scale = ShapeSpec::Scale { base: Box::new(ShapeSpec::Sphere { radius: 1.0 }), center: [0.0; 3], factor: 2.0 };
        assert!(validate_spec(&scale, 0).is_ok());
        assert!(validate_spec(&ShapeSpec::Scale { base: Box::new(ShapeSpec::Sphere { radius: 1.0 }), center: [0.0; 3], factor: 0.0 }, 0).is_err());
        assert_ne!(ModelDefinition { shape: torus, ..ModelDefinition::starter() }.fingerprint(), ModelDefinition { shape: rotate, ..ModelDefinition::starter() }.fingerprint());
        assert_ne!(ModelDefinition { shape: scale, ..ModelDefinition::starter() }.fingerprint(), ModelDefinition::starter().fingerprint());
        let mut model = ModelDefinition::starter();
        model.shape = ShapeSpec::Rotate { base: Box::new(ShapeSpec::Box { length: 10.0, width: 20.0, height: 30.0 }), axis_origin: [0.0; 3], axis_direction: [0.0, 0.0, 1.0], angle_degrees: 90.0 };
        assert_eq!(model.shape.dimension_mut("base.width"), Some(&mut 20.0));
        let mut torus_model = ModelDefinition::starter();
        torus_model.shape = ShapeSpec::Torus { major_radius: 10.0, minor_radius: 2.0 };
        assert_eq!(torus_model.shape.dimension_mut("major_radius"), Some(&mut 10.0));
        assert_eq!(torus_model.shape.dimension_mut("minor_radius"), Some(&mut 2.0));
    }

    #[test]
    fn binary_stl_layout_matches_triangle_count_and_normals() {
        let mesh = PreviewMesh {
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            indices: vec![0, 1, 2],
            face_ids: vec![1],
            volume_mm3: 1.0,
            solid_id: 1,
            ..Default::default()
        };
        let mut bytes = Vec::new();
        mesh.write_stl_binary(&mut bytes).unwrap();
        assert_eq!(bytes.len(), 84 + 50);
        assert_eq!(u32::from_le_bytes(bytes[80..84].try_into().unwrap()), 1);
        let normal = [
            f32::from_le_bytes(bytes[84..88].try_into().unwrap()),
            f32::from_le_bytes(bytes[88..92].try_into().unwrap()),
            f32::from_le_bytes(bytes[92..96].try_into().unwrap()),
        ];
        assert!((normal[2] - 1.0).abs() < 1e-6, "{normal:?}");
        let vertex = f32::from_le_bytes(bytes[96..100].try_into().unwrap());
        assert_eq!(vertex, 0.0);
        let empty = PreviewMesh::default();
        assert!(empty.write_stl_binary(&mut Vec::new()).is_err());
    }

}
