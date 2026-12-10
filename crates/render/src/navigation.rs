//! Mouse navigation: maps pointer input to camera moves, independent of any UI toolkit.
//!
//! The default bindings are Fusion 360's:
//!
//! | Input | Action |
//! |---|---|
//! | middle drag | pan |
//! | Shift + middle drag | orbit |
//! | wheel | zoom about the cursor |
//! | middle double-click | fit to view |
//!
//! The UI layer translates its events into calls on [`NavigationController`].

use glam::{DVec2, DVec3};

use crate::camera::Camera;
use crate::scene::Aabb;

/// A pointer button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointerButton {
    /// Usually the left button.
    Primary,
    /// The wheel button.
    Middle,
    /// Usually the right button.
    Secondary,
}

/// Keyboard modifiers held during a pointer event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers {
    /// Shift.
    pub shift: bool,
    /// Control (Command on macOS is reported here too by most toolkits' `command`).
    pub ctrl: bool,
    /// Alt / Option.
    pub alt: bool,
}

/// What a drag does to the camera.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavAction {
    /// Rotate about the pivot.
    Orbit,
    /// Translate in the view plane.
    Pan,
    /// Zoom by vertical motion.
    Zoom,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Drag {
    action: NavAction,
    pivot: Option<DVec3>,
    start: DVec2,
}

/// Turns pointer input into camera motion. See the [module docs](self).
#[derive(Debug, Clone, PartialEq)]
pub struct NavigationController {
    /// Zoom factor per wheel notch (scroll "line"); 0.85 means 15% closer per notch.
    pub wheel_zoom_step: f64,
    /// Zoom in when the wheel scrolls towards the user instead of away.
    pub invert_wheel: bool,
    /// Duration of animated view changes (fit, standard views) in seconds.
    pub transition_seconds: f64,
    drag: Option<Drag>,
}

impl Default for NavigationController {
    fn default() -> Self {
        Self {
            wheel_zoom_step: 0.85,
            invert_wheel: false,
            transition_seconds: 0.35,
            drag: None,
        }
    }
}

impl NavigationController {
    /// Fusion 360 bindings.
    pub fn new() -> Self {
        Self::default()
    }

    /// The drag action bound to `button` with `mods`, if any.
    pub fn binding(&self, button: PointerButton, mods: Modifiers) -> Option<NavAction> {
        match (button, mods.shift, mods.ctrl) {
            (PointerButton::Middle, true, false) => Some(NavAction::Orbit),
            (PointerButton::Middle, false, true) => Some(NavAction::Zoom),
            (PointerButton::Middle, false, false) => Some(NavAction::Pan),
            _ => None,
        }
    }

    /// Start a drag at `cursor`. `pivot` is the model point under the cursor, if the
    /// caller picked one; orbiting turns about it, otherwise about the camera target.
    /// Returns whether the drag is a navigation drag.
    pub fn drag_start(
        &mut self,
        button: PointerButton,
        mods: Modifiers,
        cursor: DVec2,
        pivot: Option<DVec3>,
    ) -> bool {
        self.drag = self.binding(button, mods).map(|action| Drag {
            action,
            pivot,
            start: cursor,
        });
        self.drag.is_some()
    }

    /// Start a drag with an explicit action (e.g. dragging the ViewCube orbits).
    pub fn drag_start_action(&mut self, action: NavAction, cursor: DVec2, pivot: Option<DVec3>) {
        self.drag = Some(Drag {
            action,
            pivot,
            start: cursor,
        });
    }

    /// The running navigation drag, if any.
    pub fn active_drag(&self) -> Option<NavAction> {
        self.drag.map(|d| d.action)
    }

    /// Apply pointer motion of `delta` pixels during a drag. Does nothing without one.
    pub fn drag_move(&mut self, camera: &mut Camera, delta: DVec2, viewport: DVec2) {
        let Some(drag) = self.drag else {
            return;
        };
        match drag.action {
            NavAction::Orbit => {
                camera.orbit_about(drag.pivot.unwrap_or(camera.target), delta, viewport)
            }
            NavAction::Pan => camera.pan(delta, viewport),
            NavAction::Zoom => {
                // Dragging up zooms in; 200 px doubles or halves the distance.
                let factor = 2f64.powf(delta.y / 200.0);
                camera.zoom_at(factor, drag.start, viewport);
            }
        }
    }

    /// End the drag.
    pub fn drag_end(&mut self) {
        self.drag = None;
    }

    /// Zoom about `cursor` for a wheel movement of `notches` (positive = away from the
    /// user, which zooms in unless [`NavigationController::invert_wheel`] is set).
    /// Fractional values from touchpads are fine.
    pub fn scroll(&self, camera: &mut Camera, notches: f64, cursor: DVec2, viewport: DVec2) {
        let notches = if self.invert_wheel { -notches } else { notches };
        camera.zoom_at(self.wheel_zoom_step.powf(notches), cursor, viewport);
    }

    /// Handle a double-click. Middle double-click fits the view to `bounds` (Fusion).
    /// Returns whether the click was consumed.
    pub fn double_click(
        &self,
        camera: &mut Camera,
        button: PointerButton,
        bounds: Option<Aabb>,
        viewport: DVec2,
    ) -> bool {
        if button != PointerButton::Middle {
            return false;
        }
        if let Some(bounds) = bounds {
            camera.animate_fit(bounds, viewport, self.transition_seconds);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VP: DVec2 = DVec2::new(800.0, 600.0);
    const SHIFT: Modifiers = Modifiers {
        shift: true,
        ctrl: false,
        alt: false,
    };

    #[test]
    fn fusion_bindings() {
        let nav = NavigationController::new();
        let none = Modifiers::default();
        assert_eq!(
            nav.binding(PointerButton::Middle, none),
            Some(NavAction::Pan)
        );
        assert_eq!(
            nav.binding(PointerButton::Middle, SHIFT),
            Some(NavAction::Orbit)
        );
        assert_eq!(nav.binding(PointerButton::Primary, none), None);
        assert_eq!(nav.binding(PointerButton::Secondary, SHIFT), None);
    }

    #[test]
    fn middle_drag_pans_and_shift_middle_orbits() {
        let mut nav = NavigationController::new();
        let mut cam = Camera::new();
        let start = cam.clone();
        assert!(nav.drag_start(
            PointerButton::Middle,
            Modifiers::default(),
            DVec2::ZERO,
            None
        ));
        nav.drag_move(&mut cam, DVec2::new(10.0, 0.0), VP);
        assert_eq!(cam.rotation, start.rotation);
        assert_ne!(cam.target, start.target);
        nav.drag_end();

        let mut cam = start.clone();
        assert!(nav.drag_start(PointerButton::Middle, SHIFT, DVec2::ZERO, None));
        nav.drag_move(&mut cam, DVec2::new(10.0, 0.0), VP);
        assert_ne!(cam.rotation, start.rotation);
        assert!((cam.target - start.target).length() < 1e-9);
        nav.drag_end();
        let before = cam.clone();
        nav.drag_move(&mut cam, DVec2::new(10.0, 0.0), VP);
        assert_eq!(cam, before, "no drag, no motion");

        assert!(!nav.drag_start(
            PointerButton::Primary,
            Modifiers::default(),
            DVec2::ZERO,
            None
        ));
    }

    #[test]
    fn wheel_zooms_in_and_inverts() {
        let mut nav = NavigationController::new();
        let mut cam = Camera::new();
        let d = cam.distance;
        nav.scroll(&mut cam, 1.0, VP / 2.0, VP);
        assert!(cam.distance < d);
        nav.invert_wheel = true;
        let d = cam.distance;
        nav.scroll(&mut cam, 1.0, VP / 2.0, VP);
        assert!(cam.distance > d);
    }

    #[test]
    fn middle_double_click_fits() {
        let nav = NavigationController::new();
        let mut cam = Camera::new();
        let bounds = Aabb {
            min: DVec3::splat(500.0),
            max: DVec3::splat(510.0),
        };
        assert!(!nav.double_click(&mut cam, PointerButton::Primary, Some(bounds), VP));
        assert!(nav.double_click(&mut cam, PointerButton::Middle, Some(bounds), VP));
        while cam.update(0.05) {}
        assert!((cam.target - bounds.center()).length() < 1e-9);
    }
}
