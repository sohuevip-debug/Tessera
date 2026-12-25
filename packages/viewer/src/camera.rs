//! Renderer-neutral camera framing and projection, ported from Tau
//! `packages/camera/src/camera-domain.ts` (baseline `6b9cfc2f`).
//!
//! The viewer's stage rotation supplies the view `direction` (target → eye) and `up`; this module
//! owns the vertical field of view (0 = orthographic, Tau default 60°), bounds fitting
//! (`frameCameraBounds`), bounds-derived near/far clip planes (`clipPlanesForCameraBounds`) and the
//! resolved native frame (`resolveCameraFrame`). `lib.rs` turns that frame into the GPU clip-space
//! coefficients shared by `cad.wgsl`, `post.wgsl` and the CPU picker.

/// Largest accepted perspective vertical field of view, in degrees (`maximumPerspectiveVerticalFieldOfView`).
pub const MAXIMUM_PERSPECTIVE_VERTICAL_FOV: f32 = 179.0;
/// Least near clip distance as a fraction of the camera's distance to its target.
pub const CAMERA_NEAR_CLIP_DISTANCE_FRACTION: f32 = 0.01;
/// Squared cross-product threshold below which an up candidate counts as parallel to the view.
pub const CAMERA_UP_PARALLEL_EPSILON: f32 = 1e-8;
/// Default fractional margin used by `frameCameraBounds`.
pub const DEFAULT_FIT_MARGIN: f32 = 0.1;

pub type Vec3 = [f32; 3];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub min: Vec3,
    pub max: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
}

/// Native endpoint projection: a field of view of zero is orthographic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Projection {
    Orthographic,
    Perspective { vertical_field_of_view: f32 },
}

impl Projection {
    pub fn is_orthographic(self) -> bool {
        matches!(self, Projection::Orthographic)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frustum {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipPlanes {
    pub near: f32,
    pub far: f32,
}

/// Canonical renderer-neutral camera view (`CameraView` in Tau).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraView {
    pub requested_vertical_field_of_view: f32,
    pub perspective_zoom: f32,
    pub target: Vec3,
    pub direction: Vec3,
    pub up: Vec3,
    pub vertical_span: f32,
    pub viewport: Viewport,
    pub bounds: Bounds,
}

/// Fully resolved native camera frame (`CameraFrame` in Tau).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraFrame {
    pub projection: Projection,
    pub zoom: f32,
    pub distance: f32,
    pub clipping: ClipPlanes,
    pub frustum: Option<Frustum>,
}

/// Camera basis (`cameraBasis` in Tau): unit direction, right and up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Basis {
    pub direction: Vec3,
    pub right: Vec3,
    pub up: Vec3,
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn magnitude(a: Vec3) -> f32 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn normalize(a: Vec3) -> Vec3 {
    let length = magnitude(a);
    if length <= 0.0 || !length.is_finite() {
        return [0.0, 0.0, 0.0];
    }
    [a[0] / length, a[1] / length, a[2] / length]
}

/// Validates a vertical field of view in degrees (`assertVerticalFieldOfView`): `0..=179`.
pub fn validate_vertical_field_of_view(vertical_field_of_view: f32) -> Result<f32, String> {
    if !vertical_field_of_view.is_finite() || !(0.0..=MAXIMUM_PERSPECTIVE_VERTICAL_FOV).contains(&vertical_field_of_view) {
        return Err(format!(
            "verticalFieldOfView must be 0 to {MAXIMUM_PERSPECTIVE_VERTICAL_FOV} degrees."
        ));
    }
    Ok(vertical_field_of_view)
}

/// Resolves the endpoint projection for a field of view (`cameraProjectionForVerticalFieldOfView`).
pub fn projection_for_vertical_field_of_view(vertical_field_of_view: f32) -> Projection {
    if vertical_field_of_view == 0.0 {
        Projection::Orthographic
    } else {
        Projection::Perspective { vertical_field_of_view }
    }
}

pub fn bounds_center(bounds: &Bounds) -> Vec3 {
    [
        (bounds.min[0] + bounds.max[0]) * 0.5,
        (bounds.min[1] + bounds.max[1]) * 0.5,
        (bounds.min[2] + bounds.max[2]) * 0.5,
    ]
}

pub fn bounds_diagonal(bounds: &Bounds) -> f32 {
    magnitude(sub(bounds.max, bounds.min))
}

pub fn bounds_corners(bounds: &Bounds) -> [Vec3; 8] {
    let [x0, y0, z0] = bounds.min;
    let [x1, y1, z1] = bounds.max;
    [
        [x0, y0, z0],
        [x1, y0, z0],
        [x0, y1, z0],
        [x1, y1, z0],
        [x0, y0, z1],
        [x1, y0, z1],
        [x0, y1, z1],
        [x1, y1, z1],
    ]
}

pub fn camera_basis(direction: Vec3, up: Vec3) -> Basis {
    let direction = normalize(direction);
    let right = normalize(cross(up, direction));
    let up = normalize(cross(direction, right));
    Basis { direction, right, up }
}

/// Keeps the preferred up axis unless it is parallel to the direction (`resolveCameraUp`).
pub fn resolve_camera_up(direction: Vec3, preferred_up: Vec3, fallback_up: Option<Vec3>) -> Vec3 {
    let unit = normalize(direction);
    for candidate in [Some(preferred_up), fallback_up, Some([0.0, 1.0, 0.0]), Some([1.0, 0.0, 0.0])]
        .into_iter()
        .flatten()
    {
        let length_squared = dot(candidate, candidate);
        let crossed = cross(unit, candidate);
        if length_squared > 0.0 && dot(crossed, crossed) > CAMERA_UP_PARALLEL_EPSILON {
            let s = 1.0 / length_squared.sqrt();
            return [candidate[0] * s, candidate[1] * s, candidate[2] * s];
        }
    }
    [0.0, 1.0, 0.0]
}

/// Target-plane vertical span of a perspective camera (`perspectiveVerticalSpan`).
pub fn perspective_vertical_span(distance: f32, vertical_field_of_view: f32, zoom: f32) -> f32 {
    (2.0 * distance * (vertical_field_of_view * std::f32::consts::PI / 360.0).tan()) / zoom
}

/// Perspective camera distance for a target-plane vertical span (`perspectiveDistanceForVerticalSpan`).
pub fn perspective_distance_for_vertical_span(vertical_span: f32, vertical_field_of_view: f32, zoom: f32) -> f32 {
    (vertical_span * zoom) / (2.0 * (vertical_field_of_view * std::f32::consts::PI / 360.0).tan())
}

/// Symmetric orthographic frustum for a vertical span (`orthographicFrustumForVerticalSpan`).
pub fn orthographic_frustum_for_vertical_span(vertical_span: f32, aspect: f32) -> Frustum {
    let half_height = vertical_span * 0.5;
    let half_width = half_height * aspect;
    Frustum { left: -half_width, right: half_width, top: half_height, bottom: -half_height }
}

/// Orthographic camera distance that keeps the bounds in front of the eye (`orthographicCameraDistance`).
pub fn orthographic_camera_distance(bounds: &Bounds, target: Vec3, direction: Vec3, vertical_span: f32) -> f32 {
    let direction = normalize(direction);
    let diagonal = bounds_diagonal(bounds);
    let foreground_extent = bounds_corners(bounds)
        .iter()
        .map(|corner| dot(sub(*corner, target), direction))
        .fold(f32::NEG_INFINITY, f32::max);
    foreground_extent.max(0.0) + diagonal.max(vertical_span)
}

/// Tight positive clip planes derived from bounds depths (`clipPlanesForCameraBounds`).
pub fn clip_planes_for_camera_bounds(
    bounds: &Bounds,
    target: Vec3,
    direction: Vec3,
    distance: f32,
    orthographic: bool,
) -> ClipPlanes {
    let direction = normalize(direction);
    let depths = bounds_corners(bounds).map(|corner| distance - dot(sub(corner, target), direction));
    let diagonal = bounds_diagonal(bounds);
    let margin = (diagonal * 0.05).max(distance * 1e-6);
    let nearest = depths.iter().copied().fold(f32::INFINITY, f32::min);
    let farthest = depths.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    // In front of every corner the nearest corner bounds the geometry: the floor never passes it,
    // at most halving it. Orthographic depth is linear in view depth, so it keeps the 1e-9 floor.
    let floor = if orthographic {
        distance * 1e-9
    } else if nearest > 0.0 {
        (distance * CAMERA_NEAR_CLIP_DISTANCE_FRACTION).min(nearest * 0.5)
    } else {
        distance * CAMERA_NEAR_CLIP_DISTANCE_FRACTION
    };
    let near = (nearest - margin).max(floor).max(f32::MIN_POSITIVE);
    let minimum_depth_range = diagonal.max(distance) * 1e-9;
    ClipPlanes { near, far: (farthest + margin).max(near + minimum_depth_range) }
}

/// Resolves native distance, projection, frustum and clip planes (`resolveCameraFrame`).
pub fn resolve_camera_frame(view: &CameraView, vertical_field_of_view: Option<f32>) -> CameraFrame {
    let field_of_view = vertical_field_of_view.unwrap_or(view.requested_vertical_field_of_view);
    let projection = projection_for_vertical_field_of_view(field_of_view);
    let aspect = view.viewport.width / view.viewport.height;
    let distance = match projection {
        Projection::Perspective { vertical_field_of_view } => perspective_distance_for_vertical_span(
            view.vertical_span,
            vertical_field_of_view,
            view.perspective_zoom,
        ),
        Projection::Orthographic => {
            orthographic_camera_distance(&view.bounds, view.target, view.direction, view.vertical_span)
        }
    };
    let clipping = clip_planes_for_camera_bounds(
        &view.bounds,
        view.target,
        view.direction,
        distance,
        projection.is_orthographic(),
    );
    let frustum = projection
        .is_orthographic()
        .then(|| orthographic_frustum_for_vertical_span(view.vertical_span, aspect));
    CameraFrame {
        projection,
        zoom: if projection.is_orthographic() { 1.0 } else { view.perspective_zoom },
        distance,
        clipping,
        frustum,
    }
}

/// Fits the view to `bounds` (`frameCameraBounds`): orthographic fits the projected half extents,
/// perspective solves the closest eye that keeps every corner inside the padded field of view and
/// returns the resulting fit zoom and vertical span.
pub fn frame_camera_bounds(view: &CameraView, bounds: &Bounds, margin: f32) -> CameraView {
    let margin = if margin.is_finite() { margin.clamp(0.0, 0.5) } else { DEFAULT_FIT_MARGIN };
    let aspect = view.viewport.width / view.viewport.height;
    let padding = (1.0 - margin).max(0.001);
    let target = bounds_center(bounds);
    let Basis { direction, right, up } = camera_basis(view.direction, view.up);
    let corners = bounds_corners(bounds);
    let epsilon = view.vertical_span * 1e-9;

    if view.requested_vertical_field_of_view == 0.0 {
        let mut half_width = corners
            .iter()
            .map(|corner| dot(sub(*corner, target), right).abs())
            .fold(0.0_f32, f32::max)
            .max(epsilon);
        let mut half_height = corners
            .iter()
            .map(|corner| dot(sub(*corner, target), up).abs())
            .fold(0.0_f32, f32::max)
            .max(epsilon);
        half_width /= padding;
        half_height /= padding;
        // Match the viewport aspect by growing the narrower half extent.
        if half_width / half_height >= aspect {
            half_height = half_width / aspect;
        }
        return CameraView { bounds: *bounds, target, vertical_span: 2.0 * half_height, ..*view };
    }

    let field_of_view_radians = view.requested_vertical_field_of_view.to_radians();
    let radius = (bounds_diagonal(bounds) * 0.5).max(epsilon);
    let model_distance = radius * 2.0 * ((std::f32::consts::PI / 6.0).tan() / (field_of_view_radians * 0.5).tan());
    let vertical_tangent = (field_of_view_radians * 0.5).tan() * padding;
    let horizontal_tangent = vertical_tangent * aspect;
    let mut fitted_distance = radius * 0.001;
    for corner in corners {
        let offset = sub(corner, target);
        let axial = dot(offset, direction);
        fitted_distance = fitted_distance
            .max(axial + dot(offset, right).abs() / horizontal_tangent)
            .max(axial + dot(offset, up).abs() / vertical_tangent)
            .max(axial + radius * 0.001);
    }
    let distance = model_distance.max(fitted_distance);
    let eye = add(target, scale(direction, distance));
    let mut maximum_right_tangent = 0.0_f32;
    let mut maximum_up_tangent = 0.0_f32;
    for corner in corners {
        let offset = sub(corner, eye);
        let depth = -dot(offset, direction);
        maximum_right_tangent = maximum_right_tangent.max(dot(offset, right).abs() / depth);
        maximum_up_tangent = maximum_up_tangent.max(dot(offset, up).abs() / depth);
    }
    let tangent = (field_of_view_radians * 0.5).tan();
    let vertical_zoom = if maximum_up_tangent == 0.0 { f32::INFINITY } else { tangent / maximum_up_tangent };
    let horizontal_zoom = if maximum_right_tangent == 0.0 {
        f32::INFINITY
    } else {
        (aspect * tangent) / maximum_right_tangent
    };
    let perspective_zoom = if maximum_right_tangent == 0.0 && maximum_up_tangent == 0.0 {
        1.0
    } else {
        vertical_zoom.min(horizontal_zoom) * padding
    };
    let vertical_span = perspective_vertical_span(distance, view.requested_vertical_field_of_view, perspective_zoom);
    CameraView { bounds: *bounds, target, perspective_zoom, vertical_span, ..*view }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(min: f32, max: f32) -> Bounds {
        Bounds { min: [min; 3], max: [max; 3] }
    }

    fn view(bounds: Bounds, direction: Vec3, up: Vec3, fov: f32, aspect: f32) -> CameraView {
        CameraView {
            requested_vertical_field_of_view: fov,
            perspective_zoom: 1.0,
            target: bounds_center(&bounds),
            direction,
            up,
            vertical_span: bounds_diagonal(&bounds),
            viewport: Viewport { width: 100.0 * aspect, height: 100.0 },
            bounds,
        }
    }

    #[test]
    fn field_of_view_validation_matches_tau_bounds() {
        assert!(validate_vertical_field_of_view(0.0).is_ok());
        assert!(validate_vertical_field_of_view(179.0).is_ok());
        assert!(validate_vertical_field_of_view(-1.0).is_err());
        assert!(validate_vertical_field_of_view(179.5).is_err());
        assert!(validate_vertical_field_of_view(f32::NAN).is_err());
        assert_eq!(projection_for_vertical_field_of_view(0.0), Projection::Orthographic);
        assert_eq!(
            projection_for_vertical_field_of_view(60.0),
            Projection::Perspective { vertical_field_of_view: 60.0 }
        );
    }

    #[test]
    fn vertical_span_and_distance_round_trip() {
        for (fov, zoom) in [(60.0_f32, 1.0_f32), (35.0, 1.4), (90.0, 0.6)] {
            let distance = 12.5;
            let span = perspective_vertical_span(distance, fov, zoom);
            let back = perspective_distance_for_vertical_span(span, fov, zoom);
            assert!((back - distance).abs() < 1e-4, "{fov}/{zoom}: {back}");
        }
        // Tau default 60 degrees: vertical span is 2 * distance * tan(30°).
        let span = perspective_vertical_span(10.0, 60.0, 1.0);
        assert!((span - 20.0 / 3.0_f32.sqrt()).abs() < 1e-4);
    }

    #[test]
    fn orthographic_frustum_and_distance() {
        let frustum = orthographic_frustum_for_vertical_span(8.0, 1.5);
        assert_eq!(frustum.top, 4.0);
        assert_eq!(frustum.bottom, -4.0);
        assert_eq!(frustum.right, 6.0);
        assert_eq!(frustum.left, -6.0);
        let bounds = cube(0.0, 10.0);
        let target = bounds_center(&bounds);
        let direction = normalize([1.0, 1.0, 1.0]);
        let distance = orthographic_camera_distance(&bounds, target, direction, 4.0);
        // Every corner must lie in front of the eye along the view direction.
        for corner in bounds_corners(&bounds) {
            assert!(dot(sub(corner, target), direction) < distance);
        }
        // A target panned past every corner still keeps the eye in front of the target.
        let panned = orthographic_camera_distance(&bounds, [50.0; 3], direction, 4.0);
        assert!(panned >= bounds_diagonal(&bounds).max(4.0));
    }

    #[test]
    fn clip_planes_bracket_the_bounds_with_tau_floor() {
        let bounds = cube(-5.0, 5.0);
        let target = bounds_center(&bounds);
        let direction = normalize([0.3, 1.0, 0.2]);
        let diagonal = bounds_diagonal(&bounds);
        for (distance, orthographic) in [(diagonal * 2.0, false), (diagonal * 2.0, true), (1.0, false)] {
            let planes = clip_planes_for_camera_bounds(&bounds, target, direction, distance, orthographic);
            assert!(planes.near > 0.0);
            assert!(planes.far > planes.near);
            let margin = (diagonal * 0.05).max(distance * 1e-6);
            for corner in bounds_corners(&bounds) {
                let depth = distance - dot(sub(corner, target), direction);
                // Corners behind the eye (camera inside the bounds) are clipped by the near plane;
                // every corner in front of the eye must fall between the clip planes.
                if depth > 0.0 {
                    assert!(depth > planes.near - 1e-4 && depth < planes.far + 1e-4, "corner depth {depth}");
                }
            }
            let nearest = bounds_corners(&bounds)
                .map(|corner| distance - dot(sub(corner, target), direction))
                .into_iter()
                .fold(f32::INFINITY, f32::min);
            if orthographic {
                assert!(planes.near >= distance * 1e-9 - 1e-6);
            } else {
                let floor = if nearest > 0.0 {
                    (distance * CAMERA_NEAR_CLIP_DISTANCE_FRACTION).min(nearest * 0.5)
                } else {
                    distance * CAMERA_NEAR_CLIP_DISTANCE_FRACTION
                };
                assert!(planes.near >= floor - 1e-5, "near {} floor {floor}", planes.near);
                assert!((planes.near - (nearest - margin).max(floor)).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn perspective_frame_fits_every_corner_inside_the_field_of_view() {
        let bounds = Bounds { min: [-2.0, 0.0, 1.0], max: [14.0, 6.0, 9.0] };
        for aspect in [0.6_f32, 1.0, 16.0 / 9.0] {
            let v = view(bounds, normalize([0.4, 0.8, 0.45]), [0.0, 0.0, 1.0], 60.0, aspect);
            let framed = frame_camera_bounds(&v, &bounds, DEFAULT_FIT_MARGIN);
            let frame = resolve_camera_frame(&framed, None);
            assert_eq!(frame.projection, Projection::Perspective { vertical_field_of_view: 60.0 });
            assert!(frame.frustum.is_none());
            let basis = camera_basis(framed.direction, framed.up);
            let eye = add(framed.target, scale(basis.direction, frame.distance));
            let tan_half = (30.0_f32.to_radians()).tan();
            // Fit zoom leaves the padded field of view around every corner.
            for corner in bounds_corners(&bounds) {
                let offset = sub(corner, eye);
                let depth = -dot(offset, basis.direction);
                assert!(depth > 0.0);
                let up_tangent = dot(offset, basis.up).abs() / depth;
                let right_tangent = dot(offset, basis.right).abs() / depth;
                assert!(up_tangent <= tan_half / frame.zoom + 1e-4, "up {up_tangent} zoom {}", frame.zoom);
                assert!(
                    right_tangent <= tan_half * aspect / frame.zoom + 1e-4,
                    "right {right_tangent} zoom {} aspect {aspect}",
                    frame.zoom
                );
            }
            assert!((frame.distance - perspective_distance_for_vertical_span(framed.vertical_span, 60.0, framed.perspective_zoom)).abs() < 1e-3);
        }
    }

    #[test]
    fn orthographic_frame_fits_every_corner_and_returns_a_frustum() {
        let bounds = Bounds { min: [-2.0, 0.0, 1.0], max: [14.0, 6.0, 9.0] };
        let aspect = 1.6;
        let v = view(bounds, normalize([0.4, 0.8, 0.45]), [0.0, 0.0, 1.0], 0.0, aspect);
        let framed = frame_camera_bounds(&v, &bounds, DEFAULT_FIT_MARGIN);
        let frame = resolve_camera_frame(&framed, None);
        assert!(frame.projection.is_orthographic());
        let frustum = frame.frustum.expect("orthographic frame carries a frustum");
        assert!((frustum.right / frustum.top - aspect).abs() < 1e-4);
        let basis = camera_basis(framed.direction, framed.up);
        let padding = 1.0 - DEFAULT_FIT_MARGIN;
        for corner in bounds_corners(&bounds) {
            let offset = sub(corner, framed.target);
            assert!(dot(offset, basis.up).abs() <= frustum.top * padding + 1e-3);
            assert!(dot(offset, basis.right).abs() <= frustum.right * padding + 1e-3);
        }
        assert_eq!(frame.zoom, 1.0);
    }

    #[test]
    fn resolve_camera_up_avoids_parallel_axes() {
        let up = resolve_camera_up([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], Some([0.0, 1.0, 0.0]));
        assert!((magnitude(up) - 1.0).abs() < 1e-5);
        assert!(dot(up, [0.0, 0.0, 1.0]).abs() < 1e-3);
        // A zero direction has no usable cross product, so Tau falls back to +Y.
        let fallback = resolve_camera_up([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], None);
        assert_eq!(fallback, [0.0, 1.0, 0.0]);
    }
}
