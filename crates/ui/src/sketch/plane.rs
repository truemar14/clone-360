//! Picking the plane for Create Sketch: the origin planes are drawn over the viewport and
//! the one under the cursor is highlighted, as in Fusion 360.

use c360_core_math::Point3;
use c360_model::naming::OriginPlane;
use c360_model::regen::origin_plane_frame;
use egui::{Color32, Pos2, Shape, Stroke};

use super::View;

const PLANES: [OriginPlane; 3] = [OriginPlane::XY, OriginPlane::XZ, OriginPlane::YZ];
const FILL: Color32 = Color32::from_rgba_unmultiplied_const(240, 190, 60, 46);
const HOVER: Color32 = Color32::from_rgba_unmultiplied_const(255, 180, 40, 110);
const EDGE: Color32 = Color32::from_rgb(200, 140, 30);

/// Create Sketch waiting for a plane.
#[derive(Debug, Clone, Default)]
pub struct PlanePick {
    /// Half the side of the drawn planes, in mm.
    pub half_size: f64,
    hover: Option<OriginPlane>,
}

impl PlanePick {
    /// A pick with planes sized to show around a model of radius `extent` (mm).
    pub fn new(extent: f64) -> Self {
        Self {
            half_size: extent.max(10.0),
            hover: None,
        }
    }

    /// The origin plane under screen point `p`: the nearest one whose square contains the
    /// hit.
    pub fn plane_at(&self, view: &View<'_>, p: Pos2) -> Option<OriginPlane> {
        PLANES
            .into_iter()
            .filter_map(|plane| {
                let (at, t) = view.hit_plane(&origin_plane_frame(plane), p)?;
                (t > 0.0 && at.x.abs() <= self.half_size && at.y.abs() <= self.half_size)
                    .then_some((plane, t))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(plane, _)| plane)
    }

    /// Draw the planes and return the one clicked this frame, if any.
    pub fn frame(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        clicked: bool,
        view: &View<'_>,
    ) -> Option<OriginPlane> {
        let pos = response.hover_pos();
        self.hover = pos.and_then(|p| self.plane_at(view, p));
        let painter = ui.painter_at(view.rect);
        let h = self.half_size;
        for plane in PLANES {
            let frame = origin_plane_frame(plane);
            let corners: Option<Vec<Pos2>> = [(-h, -h), (h, -h), (h, h), (-h, h)]
                .into_iter()
                .map(|(x, y)| view.screen(frame.to_world(&Point3::new(x, y, 0.0))))
                .collect();
            let Some(corners) = corners else { continue };
            let on = self.hover == Some(plane);
            painter.add(Shape::convex_polygon(
                corners.clone(),
                if on { HOVER } else { FILL },
                Stroke::new(if on { 2.0 } else { 1.0 }, EDGE),
            ));
        }
        ui.ctx().request_repaint();
        clicked.then_some(self.hover).flatten()
    }
}
