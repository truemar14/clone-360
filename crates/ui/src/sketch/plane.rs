//! Picking the plane for Create Sketch: the origin planes are drawn over the viewport and
//! the one under the cursor is highlighted, as in Fusion 360.

use c360_core_math::{Frame3, Point3};
use c360_model::naming::{OriginPlane, PlaneRef};
use c360_model::regen::origin_plane_frame;
use c360_model::{ComponentId, FeatureId};
use egui::{Color32, Pos2, Shape, Stroke};

use super::View;

const PLANES: [OriginPlane; 3] = [OriginPlane::XY, OriginPlane::XZ, OriginPlane::YZ];
const FILL: Color32 = Color32::from_rgba_unmultiplied_const(240, 190, 60, 46);
const HOVER: Color32 = Color32::from_rgba_unmultiplied_const(255, 180, 40, 110);
const EDGE: Color32 = Color32::from_rgb(200, 140, 30);

/// Create Sketch waiting for a plane.
#[derive(Debug, Clone)]
pub struct PlanePick {
    /// Half the side of the drawn planes, in mm.
    pub half_size: f64,
    /// The component whose origin planes are offered.
    root: ComponentId,
    /// Construction planes offered besides the origin planes.
    construction: Vec<(FeatureId, Frame3)>,
    hover: Option<PlaneRef>,
}

impl PlanePick {
    /// A pick with planes sized to show around a model of radius `extent` (mm).
    pub fn new(extent: f64, root: ComponentId) -> Self {
        Self {
            half_size: extent.max(10.0),
            root,
            construction: Vec::new(),
            hover: None,
        }
    }

    /// Also offer these construction planes.
    pub fn with_construction(mut self, planes: Vec<(FeatureId, Frame3)>) -> Self {
        self.construction = planes;
        self
    }

    fn planes(&self) -> impl Iterator<Item = (PlaneRef, Frame3)> + '_ {
        PLANES
            .into_iter()
            .map(|plane| {
                (
                    PlaneRef::Origin {
                        component: self.root,
                        plane,
                    },
                    origin_plane_frame(plane),
                )
            })
            .chain(
                self.construction
                    .iter()
                    .map(|(f, frame)| (PlaneRef::Construction(*f), *frame)),
            )
    }

    /// The plane under screen point `p`: the nearest one whose square contains the hit.
    pub fn plane_at(&self, view: &View<'_>, p: Pos2) -> Option<PlaneRef> {
        self.plane_hit(view, p).map(|(plane, _)| plane)
    }

    /// Like [`PlanePick::plane_at`], also returning the distance along the ray.
    fn plane_hit(&self, view: &View<'_>, p: Pos2) -> Option<(PlaneRef, f64)> {
        self.planes()
            .filter_map(|(plane, frame)| {
                let (at, t) = view.hit_plane(&frame, p)?;
                (t > 0.0 && at.x.abs() <= self.half_size && at.y.abs() <= self.half_size)
                    .then_some((plane, t))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Draw the planes and return the one clicked this frame, if any. `face` is the
    /// planar body face under a click, with its plane: it wins when it is nearer than
    /// any square under the cursor.
    pub fn frame(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        clicked: bool,
        view: &View<'_>,
        face: Option<(PlaneRef, Frame3)>,
    ) -> Option<PlaneRef> {
        let pos = response.hover_pos();
        self.hover = pos.and_then(|p| self.plane_at(view, p));
        let painter = ui.painter_at(view.rect);
        let h = self.half_size;
        for (plane, frame) in self.planes() {
            let corners: Option<Vec<Pos2>> = [(-h, -h), (h, -h), (h, h), (-h, h)]
                .into_iter()
                .map(|(x, y)| view.screen(frame.to_world(&Point3::new(x, y, 0.0))))
                .collect();
            let Some(corners) = corners else { continue };
            let on = self.hover.as_ref() == Some(&plane);
            painter.add(Shape::convex_polygon(
                corners.clone(),
                if on { HOVER } else { FILL },
                Stroke::new(if on { 2.0 } else { 1.0 }, EDGE),
            ));
        }
        ui.ctx().request_repaint();
        if !clicked {
            return None;
        }
        let p = pos?;
        let square = self.plane_hit(view, p);
        let face = face.and_then(|(plane, frame)| Some((plane, view.hit_plane(&frame, p)?.1)));
        match (square, face) {
            (Some(s), Some(f)) => Some(if f.1 <= s.1 { f.0 } else { s.0 }),
            (s, f) => s.or(f).map(|(plane, _)| plane),
        }
    }
}
