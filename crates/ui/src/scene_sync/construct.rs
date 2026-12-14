//! Origin and construction geometry in the viewport: planes as translucent squares with
//! an outline, axes as long lines and points as small crosses.

use c360_core_math::{Frame3, Point3, UnitVector3, Vector3};
use c360_model::Regeneration;
use c360_model::naming::{OriginAxis, OriginPlane};
use c360_render::{BodyStyle, Curve, CurveSet, CurveSetId, InstanceId, MeshData, Scene};

use crate::selection::EntityKind;

use super::SceneSync;
use crate::design::{NodeId, OriginItem, feature_node, origin_node};
use crate::shell::Shell;

/// Construction plane, axis and point colour.
pub const CONSTRUCTION_COLOR: [f32; 3] = [0.93, 0.62, 0.25];
/// Origin plane and axis colour.
pub const ORIGIN_COLOR: [f32; 3] = [0.45, 0.60, 0.85];

/// One piece of construction geometry to draw.
#[derive(Debug, Clone, Copy)]
enum Shape {
    Plane(Frame3),
    Axis(Point3, UnitVector3),
    Point(Point3),
}

/// Half the side of a drawn plane, and half the length of a drawn axis: a little more
/// than the model, so planes frame it as Fusion's do.
pub fn display_size(regen: &Regeneration) -> f64 {
    regen
        .bodies
        .iter()
        .map(|b| {
            let bb = b.solid.bounding_box();
            [bb.min.x, bb.min.y, bb.min.z, bb.max.x, bb.max.y, bb.max.z]
                .into_iter()
                .fold(0.0_f64, |m, v| m.max(v.abs()))
        })
        .fold(40.0_f64, f64::max)
        * 1.1
}

fn origin_shape(item: OriginItem) -> Shape {
    match item {
        OriginItem::Point => Shape::Point(Point3::origin()),
        OriginItem::Axis(a) => Shape::Axis(
            Point3::origin(),
            UnitVector3::new_unchecked(c360_model::regen::origin_axis_direction(a)),
        ),
        OriginItem::Plane(p) => Shape::Plane(c360_model::regen::origin_plane_frame(p)),
    }
}

fn moved(shape: Shape, xf: &c360_core_math::Rigid3) -> Shape {
    match shape {
        Shape::Point(p) => Shape::Point(xf * p),
        Shape::Axis(o, d) => Shape::Axis(xf * o, xf * d),
        Shape::Plane(f) => Shape::Plane(c360_model::regen::transform_frame(&f, xf)),
    }
}

const ORIGIN: [OriginItem; 7] = [
    OriginItem::Point,
    OriginItem::Axis(OriginAxis::X),
    OriginItem::Axis(OriginAxis::Y),
    OriginItem::Axis(OriginAxis::Z),
    OriginItem::Plane(OriginPlane::XY),
    OriginItem::Plane(OriginPlane::XZ),
    OriginItem::Plane(OriginPlane::YZ),
];

/// A square of half-side `s` on `frame`, both windings so it shows from either side.
fn quad(frame: &Frame3, s: f64) -> MeshData {
    let (x, y, n) = (
        frame.x.into_inner() * s,
        frame.y.into_inner() * s,
        frame.z.into_inner(),
    );
    let o = frame.origin;
    let corners = [o - x - y, o + x - y, o + x + y, o - x + y];
    let mut mesh = MeshData::default();
    for (tris, normal) in [([[0, 1, 2], [0, 2, 3]], n), ([[0, 2, 1], [0, 3, 2]], -n)] {
        for t in tris {
            let base = mesh.positions.len() as u32;
            for i in t {
                mesh.positions.push(corners[i]);
                mesh.normals.push(normal);
            }
            mesh.indices.extend([base, base + 1, base + 2]);
            mesh.face_ids.push(0);
        }
    }
    mesh
}

fn outline(shape: Shape, s: f64) -> Vec<Vec<Point3>> {
    match shape {
        Shape::Plane(f) => {
            let (x, y) = (f.x.into_inner() * s, f.y.into_inner() * s);
            let o = f.origin;
            vec![vec![o - x - y, o + x - y, o + x + y, o - x + y, o - x - y]]
        }
        Shape::Axis(o, d) => vec![vec![o - d.into_inner() * s, o + d.into_inner() * s]],
        Shape::Point(p) => {
            let r = s * 0.03;
            [Vector3::x(), Vector3::y(), Vector3::z()]
                .into_iter()
                .map(|v| vec![p - v * r, p + v * r])
                .collect()
        }
    }
}

/// An origin item in the scene. The origin is always in the scene, shown when its
/// browser row is visible or while a command picks planes, axes or points.
#[derive(Debug, Clone, Copy)]
pub(super) struct OriginEntry {
    pub in_browser: bool,
    pub quad: Option<InstanceId>,
    pub curves: Option<CurveSetId>,
}

impl SceneSync {
    /// Add the origin and the visible construction geometry to `scene`.
    pub(super) fn add_construction(&mut self, scene: &mut Scene, shell: &Shell) {
        let s = display_size(&shell.regen);
        // The origin shown is the active component's, where its first copy sits.
        let active = shell
            .regen
            .primary_instance(shell.document.active_component())
            .map_or_else(c360_core_math::Rigid3::identity, |i| {
                shell.regen.instances[i].world
            });
        for item in ORIGIN {
            let node = origin_node(item);
            let in_browser = shell.design.is_visible(node);
            let (quad, curves) = self.add_shape(
                scene,
                node,
                moved(origin_shape(item), &active),
                s,
                (ORIGIN_COLOR, 0.12),
                in_browser,
            );
            self.origin.push(OriginEntry {
                in_browser,
                quad,
                curves,
            });
        }
        let regen = &shell.regen;
        let shapes = regen
            .planes
            .iter()
            .map(|(f, p)| (*f, Shape::Plane(*p)))
            .chain(
                regen
                    .axes
                    .iter()
                    .map(|(f, a)| (*f, Shape::Axis(a.origin, a.direction))),
            )
            .chain(regen.points.iter().map(|(f, p)| (*f, Shape::Point(*p))));
        for (feature, shape) in shapes {
            let node = feature_node(feature);
            if shell.design.is_visible(node) {
                self.add_shape(scene, node, shape, s, (CONSTRUCTION_COLOR, 0.22), true);
            }
        }
    }

    /// Add one plane, axis or point: a square (planes) and a curve set of its outline.
    fn add_shape(
        &mut self,
        scene: &mut Scene,
        node: NodeId,
        shape: Shape,
        s: f64,
        (color, opacity): ([f32; 3], f32),
        visible: bool,
    ) -> (Option<InstanceId>, Option<CurveSetId>) {
        let mut quad_instance = None;
        if let Shape::Plane(frame) = shape {
            let style = BodyStyle {
                color,
                opacity,
                visible,
                show_edges: false,
            };
            match scene
                .add_mesh(&quad(&frame, s))
                .and_then(|m| scene.add_instance(m, Default::default(), style))
            {
                Ok(instance) => {
                    scene.set_sectioned(instance, false);
                    self.construction_quads.insert(instance, node);
                    quad_instance = Some(instance);
                }
                Err(e) => log::error!("construction plane rejected by the renderer: {e}"),
            }
        }
        let curves: Vec<Curve> = outline(shape, s)
            .into_iter()
            .enumerate()
            .map(|(i, points)| Curve {
                id: i as u32,
                points,
            })
            .collect();
        let set = CurveSet {
            curves,
            color,
            width: 1.5,
            visible,
        };
        let curves = match scene.add_curves(&set) {
            Ok(id) => {
                self.construction_curves.insert(id, node);
                Some(id)
            }
            Err(e) => {
                log::error!("construction geometry rejected by the renderer: {e}");
                None
            }
        };
        (quad_instance, curves)
    }

    /// Show, hide and arm construction geometry for the current selection: plane
    /// squares take clicks only while a command picks construction geometry (otherwise a
    /// click goes through them to the face behind, and a plane is picked by its outline),
    /// and the origin shows while its row is visible or a command picks construction
    /// geometry.
    pub(super) fn sync_construction_visibility(&self, scene: &mut Scene, shell: &Shell) {
        let picking = shell
            .selection
            .command_filter()
            .is_some_and(|f| f.allows(EntityKind::Construction));
        for &instance in self.construction_quads.keys() {
            if scene.is_pickable(instance) != picking {
                scene.set_pickable(instance, picking);
            }
        }
        for o in &self.origin {
            let show = o.in_browser || picking;
            if let Some(q) = o.quad
                && scene.instance(q).is_some_and(|i| i.style.visible != show)
                && let Some(i) = scene.instance_mut(q)
            {
                i.style.visible = show;
            }
            if let Some(c) = o.curves
                && scene.curves_visible(c) != Some(show)
            {
                scene.set_curves_visible(c, show);
            }
        }
    }
}
