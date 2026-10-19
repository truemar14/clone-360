//! The viewport camera: orbit/pan/zoom, perspective and orthographic projection, fit to
//! view, standard views and animated transitions between them.
//!
//! The camera is an orbit camera: it looks at `target` from `distance` away with
//! orientation `rotation`. Orthographic projection derives its visible height from the
//! same distance (`2·distance·tan(fov/2)`), so toggling the projection keeps the framing.
//!
//! Depth uses reverse-Z (near plane maps to 1, far to 0) with an infinite far plane in
//! perspective, which keeps depth precision usable across the huge size ranges CAD models
//! span. All camera math is `f64`; only the final matrices are converted to `f32`.

use std::f64::consts::{FRAC_PI_2, PI};

use glam::{DMat3, DMat4, DQuat, DVec2, DVec3, DVec4};

use crate::scene::Aabb;

/// Which world axis points up on screen in the standard views (Fusion's "default modeling
/// orientation").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UpAxis {
    /// Y up (Fusion's default): the ground plane is XZ and Front looks along -Z.
    #[default]
    Y,
    /// Z up: the ground plane is XY and Front looks along +Y.
    Z,
}

/// Perspective or orthographic projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Projection {
    /// Perspective with the camera's vertical field of view.
    #[default]
    Perspective,
    /// Parallel projection.
    Orthographic,
}

/// How dragging orbits the camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OrbitMode {
    /// Turntable: horizontal drags spin about the world up axis, so the horizon stays level
    /// (Fusion's "constrained orbit").
    #[default]
    Constrained,
    /// Trackball-like: drags rotate about the camera's own axes.
    Free,
}

/// The named views of the ViewCube faces plus Home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StandardView {
    /// Looking down onto the ground plane.
    Top,
    /// Looking up from below.
    Bottom,
    /// Looking at the front.
    Front,
    /// Looking at the back.
    Back,
    /// Looking at the left side.
    Left,
    /// Looking at the right side.
    Right,
    /// The front-top-right isometric view.
    Home,
}

impl StandardView {
    /// The view direction in cube coordinates `(right, up, front)`: the eye sits at
    /// `target + direction`.
    pub fn cube_direction(self) -> DVec3 {
        match self {
            Self::Top => DVec3::Y,
            Self::Bottom => DVec3::NEG_Y,
            Self::Front => DVec3::Z,
            Self::Back => DVec3::NEG_Z,
            Self::Left => DVec3::NEG_X,
            Self::Right => DVec3::X,
            Self::Home => DVec3::ONE,
        }
    }
}

/// Where the camera is: what an animation interpolates.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Pose {
    target: DVec3,
    distance: f64,
    rotation: DQuat,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Animation {
    from: Pose,
    to: Pose,
    elapsed: f64,
    duration: f64,
}

/// Near and far clip distances along the view direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DepthRange {
    /// Near plane distance (positive in perspective; may be negative in orthographic).
    pub near: f64,
    /// Far plane distance (ignored in perspective, which uses an infinite far plane).
    pub far: f64,
}

/// See the [module docs](self).
#[derive(Debug, Clone, PartialEq)]
pub struct Camera {
    /// The point the camera looks at and orbits around.
    pub target: DVec3,
    /// Distance from the eye to `target`.
    pub distance: f64,
    /// Camera-to-world rotation. The camera looks along its local -Z with +Y up.
    pub rotation: DQuat,
    /// Perspective or orthographic.
    pub projection: Projection,
    /// Vertical field of view in radians (also sets the orthographic scale).
    pub fov_y: f64,
    /// Which axis is up in the standard views.
    pub up_axis: UpAxis,
    /// Turntable or free orbit.
    pub orbit_mode: OrbitMode,
    animation: Option<Animation>,
}

impl Default for Camera {
    fn default() -> Self {
        let mut camera = Self {
            target: DVec3::ZERO,
            distance: 200.0,
            rotation: DQuat::IDENTITY,
            projection: Projection::Perspective,
            fov_y: 40f64.to_radians(),
            up_axis: UpAxis::Y,
            orbit_mode: OrbitMode::Constrained,
            animation: None,
        };
        camera.set_view(StandardView::Home);
        camera
    }
}

const MIN_DISTANCE: f64 = 1e-6;
const MAX_DISTANCE: f64 = 1e9;

impl Camera {
    /// A camera at the Home view looking at the origin.
    pub fn new() -> Self {
        Self::default()
    }

    /// Eye position.
    pub fn eye(&self) -> DVec3 {
        self.target - self.forward() * self.distance
    }

    /// Unit view direction.
    pub fn forward(&self) -> DVec3 {
        self.rotation * DVec3::NEG_Z
    }

    /// Unit screen-up direction.
    pub fn up(&self) -> DVec3 {
        self.rotation * DVec3::Y
    }

    /// Unit screen-right direction.
    pub fn right(&self) -> DVec3 {
        self.rotation * DVec3::X
    }

    /// World-to-view transform.
    pub fn view_matrix(&self) -> DMat4 {
        DMat4::from_rotation_translation(self.rotation, self.eye()).inverse()
    }

    /// Visible height of the focal plane (through `target`) in world units. This is the
    /// orthographic view height and the perspective scale at the target.
    pub fn focal_height(&self) -> f64 {
        2.0 * self.distance * (self.fov_y * 0.5).tan()
    }

    /// Clip distances that enclose `bounds` (the scene) as tightly as is safe.
    pub fn depth_range(&self, bounds: Option<Aabb>) -> DepthRange {
        let (center_depth, radius) = match bounds {
            Some(b) => (
                (b.center() - self.eye()).dot(self.forward()),
                b.radius().max(1e-9),
            ),
            None => (self.distance, self.distance),
        };
        match self.projection {
            Projection::Perspective => DepthRange {
                // Reverse-Z with an infinite far plane: a small near plane costs little
                // precision, so stay well in front of the nearest geometry.
                near: ((center_depth - radius) * 0.9)
                    .max(self.distance * 1e-3)
                    .max(MIN_DISTANCE),
                far: f64::INFINITY,
            },
            Projection::Orthographic => {
                // Leave room for the ground grid, which extends past the model.
                let margin = radius.max(self.distance);
                DepthRange {
                    near: center_depth - radius - margin,
                    far: center_depth + radius + margin,
                }
            }
        }
    }

    /// View-to-clip transform (reverse-Z, depth in 0..=1) for a viewport of `aspect`
    /// (width / height).
    pub fn projection_matrix(&self, aspect: f64, depth: DepthRange) -> DMat4 {
        let aspect = if aspect.is_finite() && aspect > 0.0 {
            aspect
        } else {
            1.0
        };
        match self.projection {
            Projection::Perspective => {
                // Right-handed, infinite far plane: clip z = near and w = -z_view, so
                // depth = near / distance (1 at the near plane, approaching 0 far away).
                let f = 1.0 / (self.fov_y * 0.5).tan();
                DMat4::from_cols(
                    DVec4::new(f / aspect, 0.0, 0.0, 0.0),
                    DVec4::new(0.0, f, 0.0, 0.0),
                    DVec4::new(0.0, 0.0, 0.0, -1.0),
                    DVec4::new(0.0, 0.0, depth.near, 0.0),
                )
            }
            Projection::Orthographic => {
                let h = self.focal_height() * 0.5;
                let w = h * aspect;
                // depth = (far - distance) / (far - near): 1 at the near plane, 0 at far.
                let range = (depth.far - depth.near).max(1e-12);
                DMat4::from_cols(
                    DVec4::new(1.0 / w, 0.0, 0.0, 0.0),
                    DVec4::new(0.0, 1.0 / h, 0.0, 0.0),
                    DVec4::new(0.0, 0.0, 1.0 / range, 0.0),
                    DVec4::new(0.0, 0.0, depth.far / range, 1.0),
                )
            }
        }
    }

    /// Normalised device coordinates (x right, y up, both -1..=1) of a cursor position in
    /// pixels from the viewport's top-left corner.
    fn ndc(cursor: DVec2, viewport: DVec2) -> DVec2 {
        let size = viewport.max(DVec2::ONE);
        DVec2::new(2.0 * cursor.x / size.x - 1.0, 1.0 - 2.0 * cursor.y / size.y)
    }

    fn aspect(viewport: DVec2) -> f64 {
        let size = viewport.max(DVec2::ONE);
        size.x / size.y
    }

    /// The point on the focal plane under `cursor`.
    fn focal_point(&self, cursor: DVec2, viewport: DVec2) -> DVec3 {
        let ndc = Self::ndc(cursor, viewport);
        let half_h = self.focal_height() * 0.5;
        self.target
            + self.right() * ndc.x * half_h * Self::aspect(viewport)
            + self.up() * ndc.y * half_h
    }

    /// The picking ray through `cursor` (pixels from the top-left of a `viewport`-sized
    /// view): `(origin, unit direction)`. In orthographic projection the origin lies on
    /// the plane through the eye.
    pub fn ray(&self, cursor: DVec2, viewport: DVec2) -> (DVec3, DVec3) {
        let through = self.focal_point(cursor, viewport);
        match self.projection {
            Projection::Perspective => (self.eye(), (through - self.eye()).normalize()),
            Projection::Orthographic => (through - self.forward() * self.distance, self.forward()),
        }
    }

    /// Project a world point to pixels from the viewport's top-left. Returns `(x, y,
    /// view depth)`, or `None` if the point is behind a perspective camera.
    pub fn world_to_screen(&self, p: DVec3, viewport: DVec2) -> Option<DVec3> {
        let v = self.view_matrix().transform_point3(p);
        let depth = -v.z;
        let half_h = match self.projection {
            Projection::Perspective => {
                if depth <= 0.0 {
                    return None;
                }
                depth * (self.fov_y * 0.5).tan()
            }
            Projection::Orthographic => self.focal_height() * 0.5,
        };
        let ndc = DVec2::new(v.x / (half_h * Self::aspect(viewport)), v.y / half_h);
        let size = viewport.max(DVec2::ONE);
        Some(DVec3::new(
            (ndc.x + 1.0) * 0.5 * size.x,
            (1.0 - ndc.y) * 0.5 * size.y,
            depth,
        ))
    }

    /// World units covered by one pixel at view depth `depth`.
    pub fn pixel_size(&self, depth: f64, viewport: DVec2) -> f64 {
        let h = viewport.y.max(1.0);
        match self.projection {
            Projection::Perspective => 2.0 * depth.max(0.0) * (self.fov_y * 0.5).tan() / h,
            Projection::Orthographic => self.focal_height() / h,
        }
    }

    fn pose(&self) -> Pose {
        Pose {
            target: self.target,
            distance: self.distance,
            rotation: self.rotation,
        }
    }

    fn apply(&mut self, pose: Pose) {
        self.target = pose.target;
        self.distance = pose.distance.clamp(MIN_DISTANCE, MAX_DISTANCE);
        self.rotation = pose.rotation.normalize();
    }

    /// Orbit by a pointer drag of `delta` pixels about `target`.
    pub fn orbit(&mut self, delta: DVec2, viewport: DVec2) {
        self.orbit_about(self.target, delta, viewport);
    }

    /// Orbit by a pointer drag of `delta` pixels about an arbitrary `pivot` (e.g. the point
    /// under the cursor when the drag started). Dragging across the viewport's height
    /// turns the view by 180 degrees.
    pub fn orbit_about(&mut self, pivot: DVec3, delta: DVec2, viewport: DVec2) {
        self.animation = None;
        let speed = PI / viewport.y.max(1.0);
        let world_up = self.up_vector();
        let yaw_axis = match self.orbit_mode {
            OrbitMode::Constrained => world_up,
            OrbitMode::Free => self.up(),
        };
        let yaw = DQuat::from_axis_angle(yaw_axis, -delta.x * speed);
        // Pitching by θ tilts the view direction towards screen-up, lowering the elevation
        // by θ.
        let mut angle = -delta.y * speed;
        if self.orbit_mode == OrbitMode::Constrained {
            // Stop at the poles instead of flipping over them.
            let elevation = self.elevation();
            let limit = (FRAC_PI_2 - 1e-4).max(elevation.abs());
            angle = elevation - (elevation - angle).clamp(-limit, limit);
        }
        let pitch = DQuat::from_axis_angle(self.right(), angle);
        let turn = (yaw * pitch).normalize();
        let eye = pivot + turn * (self.eye() - pivot);
        let mut rotation = (turn * self.rotation).normalize();
        if self.orbit_mode == OrbitMode::Constrained {
            rotation = level(rotation, world_up);
        }
        let target = eye + (rotation * DVec3::NEG_Z) * self.distance;
        self.apply(Pose {
            target,
            distance: self.distance,
            rotation,
        });
    }

    /// Pan by a pointer drag of `delta` pixels: the focal plane follows the cursor.
    pub fn pan(&mut self, delta: DVec2, viewport: DVec2) {
        self.animation = None;
        let scale = self.focal_height() / viewport.y.max(1.0);
        self.target += (self.up() * delta.y - self.right() * delta.x) * scale;
    }

    /// Zoom by `factor` (< 1 zooms in) keeping the point under `cursor` fixed on screen.
    pub fn zoom_at(&mut self, factor: f64, cursor: DVec2, viewport: DVec2) {
        self.animation = None;
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let factor = factor.clamp(MIN_DISTANCE / self.distance, MAX_DISTANCE / self.distance);
        let anchor = self.focal_point(cursor, viewport);
        self.target = anchor + (self.target - anchor) * factor;
        self.distance *= factor;
    }

    /// Frame `bounds` so the whole box is visible, keeping the view direction.
    pub fn fit(&mut self, bounds: Aabb, viewport: DVec2) {
        let to = self.fitted(self.pose(), bounds, viewport);
        self.animation = None;
        self.apply(to);
    }

    /// Like [`Camera::fit`] but animated over `duration` seconds.
    pub fn animate_fit(&mut self, bounds: Aabb, viewport: DVec2, duration: f64) {
        let to = self.fitted(self.pose(), bounds, viewport);
        self.animate_to(to, duration);
    }

    fn fitted(&self, pose: Pose, bounds: Aabb, viewport: DVec2) -> Pose {
        let radius = bounds.radius().max(1e-6);
        let half_v = self.fov_y * 0.5;
        let half_h = (half_v.tan() * Self::aspect(viewport)).atan();
        let distance = 1.15 * radius / half_v.min(half_h).sin();
        Pose {
            target: bounds.center(),
            distance,
            rotation: pose.rotation,
        }
    }

    /// The world up axis of the standard views.
    pub fn up_vector(&self) -> DVec3 {
        match self.up_axis {
            UpAxis::Y => DVec3::Y,
            UpAxis::Z => DVec3::Z,
        }
    }

    /// Map cube coordinates `(right, up, front)` to world coordinates for the current
    /// [`UpAxis`].
    pub fn cube_to_world(&self) -> DMat3 {
        match self.up_axis {
            UpAxis::Y => DMat3::IDENTITY,
            // right = +X, up = +Z, front (towards the viewer) = -Y.
            UpAxis::Z => DMat3::from_cols(DVec3::X, DVec3::Z, DVec3::NEG_Y),
        }
    }

    /// The rotation that looks from `target + cube_direction` (in cube coordinates) towards
    /// the target, with the cube's up axis pointing up on screen (or the front pointing up
    /// when looking straight down or up, as Fusion does).
    pub fn rotation_for(&self, cube_direction: DVec3) -> DQuat {
        let to_world = self.cube_to_world();
        let back = (to_world * cube_direction).normalize();
        let world_up = to_world * DVec3::Y;
        let front = to_world * DVec3::Z;
        let up_hint = if back.dot(world_up).abs() > 0.999 {
            -front * back.dot(world_up).signum()
        } else {
            world_up
        };
        let right = up_hint.cross(back).normalize();
        let up = back.cross(right);
        DQuat::from_mat3(&DMat3::from_cols(right, up, back)).normalize()
    }

    /// Jump to a standard view, keeping target and distance.
    pub fn set_view(&mut self, view: StandardView) {
        self.animation = None;
        self.rotation = self.rotation_for(view.cube_direction());
    }

    /// Animate to look from `cube_direction` (see [`Camera::rotation_for`]) over `duration`
    /// seconds; used by the ViewCube.
    pub fn animate_to_direction(&mut self, cube_direction: DVec3, duration: f64) {
        let to = Pose {
            rotation: self.rotation_for(cube_direction),
            ..self.pose()
        };
        self.animate_to(to, duration);
    }

    /// Animate to look from `world_direction` at `bounds` and frame them (Fusion's Look At
    /// on a selected face, with the face normal as the direction).
    pub fn animate_look_at(
        &mut self,
        world_direction: DVec3,
        bounds: Aabb,
        viewport: DVec2,
        duration: f64,
    ) {
        let cube = self.cube_to_world().transpose() * world_direction;
        let rotated = Pose {
            rotation: self.rotation_for(cube),
            ..self.pose()
        };
        let to = self.fitted(rotated, bounds, viewport);
        self.animate_to(to, duration);
    }

    /// Animate to a standard view over `duration` seconds.
    pub fn animate_to_view(&mut self, view: StandardView, duration: f64) {
        self.animate_to_direction(view.cube_direction(), duration);
    }

    /// Animate to a standard view and frame `bounds` at the same time (Fusion's Home).
    pub fn animate_to_view_fit(
        &mut self,
        view: StandardView,
        bounds: Aabb,
        viewport: DVec2,
        duration: f64,
    ) {
        let rotated = Pose {
            rotation: self.rotation_for(view.cube_direction()),
            ..self.pose()
        };
        let to = self.fitted(rotated, bounds, viewport);
        self.animate_to(to, duration);
    }

    fn animate_to(&mut self, to: Pose, duration: f64) {
        if duration <= 0.0 {
            self.animation = None;
            self.apply(to);
            return;
        }
        let from = self.pose();
        // Take the short way round.
        let to_rotation = if from.rotation.dot(to.rotation) < 0.0 {
            -to.rotation
        } else {
            to.rotation
        };
        self.animation = Some(Animation {
            from,
            to: Pose {
                rotation: to_rotation,
                ..to
            },
            elapsed: 0.0,
            duration,
        });
    }

    /// Whether a transition is running (the caller should keep requesting frames).
    pub fn is_animating(&self) -> bool {
        self.animation.is_some()
    }

    /// Advance a running transition by `dt` seconds. Returns whether it is still running.
    pub fn update(&mut self, dt: f64) -> bool {
        let Some(mut anim) = self.animation.take() else {
            return false;
        };
        anim.elapsed += dt.max(0.0);
        let t = (anim.elapsed / anim.duration).min(1.0);
        let s = t * t * (3.0 - 2.0 * t);
        let (a, b) = (anim.from, anim.to);
        self.apply(Pose {
            target: a.target.lerp(b.target, s),
            // Interpolate distance geometrically so zooming feels uniform.
            distance: a.distance * (b.distance / a.distance).powf(s),
            rotation: a.rotation.slerp(b.rotation, s),
        });
        if t < 1.0 {
            self.animation = Some(anim);
        }
        t < 1.0
    }

    /// Elevation of the view direction above the ground plane in radians (positive when
    /// looking down).
    pub fn elevation(&self) -> f64 {
        (-self.forward().dot(self.up_vector()))
            .clamp(-1.0, 1.0)
            .asin()
    }
}

/// Remove roll: turn `rotation` about its view axis so screen-right lies in the ground
/// plane. Leaves it unchanged when looking straight along `up`, where roll is undefined.
fn level(rotation: DQuat, up: DVec3) -> DQuat {
    let back = rotation * DVec3::Z;
    let horizontal = up.cross(back);
    if horizontal.length_squared() < 1e-12 {
        return rotation;
    }
    // The horizontal direction perpendicular to the view, on the side of the current right.
    let right = horizontal.normalize() * horizontal.dot(rotation * DVec3::X).signum();
    let screen_up = back.cross(right);
    DQuat::from_mat3(&DMat3::from_cols(right, screen_up, back)).normalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    const VP: DVec2 = DVec2::new(800.0, 600.0);

    fn close(a: DVec3, b: DVec3) -> bool {
        (a - b).length() < 1e-9 * (1.0 + a.length().max(b.length()))
    }

    #[test]
    fn standard_views_y_up() {
        let mut c = Camera::new();
        c.set_view(StandardView::Front);
        assert!(close(c.forward(), DVec3::NEG_Z));
        assert!(close(c.up(), DVec3::Y));
        c.set_view(StandardView::Top);
        assert!(close(c.forward(), DVec3::NEG_Y));
        // Looking down, the front of the model is at the bottom of the screen.
        assert!(close(c.up(), DVec3::NEG_Z));
        c.set_view(StandardView::Right);
        assert!(close(c.forward(), DVec3::NEG_X));
        c.set_view(StandardView::Home);
        assert!(close(c.forward(), -DVec3::ONE.normalize()));
        assert!(c.up().dot(DVec3::Y) > 0.0);
        assert!(
            c.right().y.abs() < 1e-12,
            "home view keeps the horizon level"
        );
    }

    #[test]
    fn standard_views_z_up() {
        let mut c = Camera {
            up_axis: UpAxis::Z,
            ..Camera::new()
        };
        c.set_view(StandardView::Front);
        assert!(close(c.forward(), DVec3::Y));
        assert!(close(c.up(), DVec3::Z));
        c.set_view(StandardView::Top);
        assert!(close(c.forward(), DVec3::NEG_Z));
        assert!(close(c.up(), DVec3::Y));
        c.set_view(StandardView::Right);
        assert!(close(c.forward(), DVec3::NEG_X));
    }

    #[test]
    fn ray_and_projection_agree() {
        for projection in [Projection::Perspective, Projection::Orthographic] {
            let mut c = Camera {
                projection,
                ..Camera::new()
            };
            c.target = DVec3::new(10.0, -3.0, 4.0);
            let cursor = DVec2::new(123.0, 456.0);
            let (o, d) = c.ray(cursor, VP);
            let p = o + d * 150.0;
            let s = c.world_to_screen(p, VP).unwrap();
            assert!(
                (s.truncate() - cursor).length() < 1e-6,
                "{projection:?}: {s}"
            );

            // The clip-space projection agrees with world_to_screen.
            let m = c.projection_matrix(VP.x / VP.y, c.depth_range(None)) * c.view_matrix();
            let clip = m * p.extend(1.0);
            let ndc = clip.truncate() / clip.w;
            let px = DVec2::new((ndc.x + 1.0) * 0.5 * VP.x, (1.0 - ndc.y) * 0.5 * VP.y);
            assert!((px - cursor).length() < 1e-6, "{projection:?}: {px}");
            assert!((0.0..=1.0).contains(&ndc.z));
        }
    }

    #[test]
    fn depth_is_reversed() {
        for projection in [Projection::Perspective, Projection::Orthographic] {
            let c = Camera {
                projection,
                ..Camera::new()
            };
            let bounds = Aabb {
                min: DVec3::splat(-10.0),
                max: DVec3::splat(10.0),
            };
            let range = c.depth_range(Some(bounds));
            let m = c.projection_matrix(1.0, range) * c.view_matrix();
            let depth = |p: DVec3| {
                let clip = m * p.extend(1.0);
                clip.z / clip.w
            };
            let near = depth(c.eye() + c.forward() * (c.distance - 5.0));
            let far = depth(c.eye() + c.forward() * (c.distance + 5.0));
            assert!(near > far, "{projection:?}: {near} vs {far}");
            for corner in bounds.corners() {
                assert!(
                    (0.0..=1.0).contains(&depth(corner)),
                    "{projection:?} clips the model"
                );
            }
        }
    }

    #[test]
    fn zoom_keeps_cursor_point_fixed() {
        for projection in [Projection::Perspective, Projection::Orthographic] {
            let mut c = Camera {
                projection,
                ..Camera::new()
            };
            let cursor = DVec2::new(600.0, 150.0);
            let anchor = c.focal_point(cursor, VP);
            c.zoom_at(0.5, cursor, VP);
            assert!((c.distance - 100.0).abs() < 1e-9);
            let s = c.world_to_screen(anchor, VP).unwrap();
            assert!((s.truncate() - cursor).length() < 1e-6, "{projection:?}");
        }
    }

    #[test]
    fn pan_moves_with_cursor() {
        let mut c = Camera::new();
        let start = DVec2::new(400.0, 300.0);
        let p = c.focal_point(start, VP);
        c.pan(DVec2::new(40.0, -25.0), VP);
        let s = c.world_to_screen(p, VP).unwrap();
        assert!((s.truncate() - (start + DVec2::new(40.0, -25.0))).length() < 1e-6);
    }

    #[test]
    fn constrained_orbit_keeps_horizon_and_stops_at_pole() {
        let mut c = Camera::new();
        let target = c.target;
        c.orbit(DVec2::new(137.0, 41.0), VP);
        assert!(c.right().y.abs() < 1e-9, "horizon tilted");
        assert!(close(c.target, target));
        for _ in 0..50 {
            c.orbit(DVec2::new(0.0, 100.0), VP);
        }
        assert!(c.forward().dot(DVec3::Y).abs() <= 1.0);
        assert!(c.up().dot(DVec3::Y) > -1e-6, "camera flipped over the pole");
    }

    #[test]
    fn constrained_orbit_removes_roll_left_by_free_orbit() {
        let mut c = Camera::new();
        c.orbit_mode = OrbitMode::Free;
        for _ in 0..5 {
            c.orbit(DVec2::new(60.0, 45.0), VP);
        }
        assert!(
            c.right().y.abs() > 1e-3,
            "free orbit should have rolled the view"
        );
        c.orbit_mode = OrbitMode::Constrained;
        c.orbit(DVec2::new(5.0, 0.0), VP);
        assert!(
            c.right().y.abs() < 1e-9,
            "horizon still tilted: {}",
            c.right()
        );
    }

    #[test]
    fn orbit_about_pivot_keeps_pivot_on_screen() {
        let mut c = Camera::new();
        let pivot = DVec3::new(30.0, 5.0, -10.0);
        let before = c.world_to_screen(pivot, VP).unwrap();
        c.orbit_about(pivot, DVec2::new(0.0, 0.0), VP);
        assert!((c.world_to_screen(pivot, VP).unwrap() - before).length() < 1e-6);
        c.orbit_about(pivot, DVec2::new(80.0, 30.0), VP);
        let d = (c.eye() - pivot).length();
        let d0 = (Camera::new().eye() - pivot).length();
        assert!((d - d0).abs() < 1e-6, "pivot distance changed");
    }

    #[test]
    fn fit_contains_bounds() {
        for projection in [Projection::Perspective, Projection::Orthographic] {
            let mut c = Camera {
                projection,
                ..Camera::new()
            };
            let bounds = Aabb {
                min: DVec3::new(100.0, 0.0, 0.0),
                max: DVec3::new(140.0, 10.0, 25.0),
            };
            c.fit(bounds, VP);
            for corner in bounds.corners() {
                let s = c.world_to_screen(corner, VP).unwrap();
                assert!(
                    s.x >= 0.0 && s.x <= VP.x && s.y >= 0.0 && s.y <= VP.y,
                    "{s}"
                );
            }
        }
    }

    #[test]
    fn animation_reaches_target() {
        let mut c = Camera::new();
        c.animate_to_view(StandardView::Top, 0.3);
        assert!(c.is_animating());
        let mut steps = 0;
        while c.update(1.0 / 60.0) {
            steps += 1;
            assert!(steps < 100);
        }
        assert!(close(c.forward(), DVec3::NEG_Y));
        assert!(!c.is_animating());
        c.animate_to_view(StandardView::Front, 0.3);
        c.pan(DVec2::new(1.0, 0.0), VP);
        assert!(!c.is_animating(), "user input cancels the transition");
    }

    #[test]
    fn projection_switch_keeps_scale_at_target() {
        let mut c = Camera::new();
        let p = c.target + c.right() * 10.0;
        let a = c.world_to_screen(p, VP).unwrap();
        c.projection = Projection::Orthographic;
        let b = c.world_to_screen(p, VP).unwrap();
        assert!((a.truncate() - b.truncate()).length() < 1e-6);
    }
}
