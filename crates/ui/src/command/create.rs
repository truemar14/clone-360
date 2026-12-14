//! Sweep, Loft, Hole, Rectangular Pattern, Circular Pattern and Mirror: dialogs that add
//! these features with a live preview, editable from the timeline.
//!
//! They work like [`FeatureCommand`](super::FeatureCommand): the command opens a history
//! group when it starts, adds (or, when editing, updates) the feature while its inputs
//! are valid so the viewport shows the result as the user types, closes the group into
//! one undo step on OK and aborts it on Cancel.
//!
//! Everything these dialogs pick (profiles, sketch curves and points, bodies, timeline
//! features, axes and planes) keeps its identity while the preview changes the bodies,
//! so picks are stored as they are. A stored reference an edit cannot show as a pick
//! (a body face, say) is kept until the user picks something else in that field.

use c360_model::feature::{
    CircularPatternFeature, HoleExtent, HoleFeature, HoleKind, LoftFeature, MirrorFeature,
    PatternDirection, PatternTarget, RectangularPatternFeature, SketchCurveRef, SweepFeature,
    SweepOrientation, ThreadSpec,
};
use c360_model::naming::{AxisRef, PointRef};
use c360_model::sketch::ProfileRef;
use c360_model::threads;
use c360_model::{
    Document, Feature, FeatureId, FeatureKind, ParamId, PlaneRef, Regeneration, SketchEntityId,
};
use c360_sketch::EntityKind as SketchKind;

use super::feature::{OPERATIONS, axis_entity, axis_ref, operation_index, preselected_profile};
use super::{Command, CommandContext, CommandError, CommandSpec, DialogCommand};
use crate::design::{self, DesignView, Health, OriginItem, sentence};
use crate::selection::{EntityKind, EntityRef, PickMode};

/// Which feature the command builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateType {
    /// Sweep.
    Sweep,
    /// Loft.
    Loft,
    /// Hole.
    Hole,
    /// Rectangular pattern.
    RectangularPattern,
    /// Circular pattern.
    CircularPattern,
    /// Mirror.
    Mirror,
}

impl CreateType {
    /// The feature type a command id builds, if it is one of these.
    pub fn for_command(id: &str) -> Option<Self> {
        Some(match id {
            "sweep" => Self::Sweep,
            "loft" => Self::Loft,
            "hole" => Self::Hole,
            "rectangular_pattern" => Self::RectangularPattern,
            "circular_pattern" => Self::CircularPattern,
            "mirror" => Self::Mirror,
            _ => return None,
        })
    }

    /// The command that edits a feature of this kind, if it is one of these.
    pub fn command_for(kind: &FeatureKind) -> Option<&'static str> {
        Some(match kind {
            FeatureKind::Sweep(_) => "sweep",
            FeatureKind::Loft(_) => "loft",
            FeatureKind::Hole(_) => "hole",
            FeatureKind::RectangularPattern(_) => "rectangular_pattern",
            FeatureKind::CircularPattern(_) => "circular_pattern",
            FeatureKind::Mirror(_) => "mirror",
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Sweep => "Sweep",
            Self::Loft => "Loft",
            Self::Hole => "Hole",
            Self::RectangularPattern => "Rectangular Pattern",
            Self::CircularPattern => "Circular Pattern",
            Self::Mirror => "Mirror",
        }
    }
}

// Field indices; they follow the specs in the registry.
pub(crate) mod sw {
    pub const PROFILE: usize = 0;
    pub const PATH: usize = 1;
    pub const ORIENTATION: usize = 2;
    pub const OPERATION: usize = 3;
}
pub(crate) mod lo {
    pub const PROFILES: usize = 0;
    pub const OPERATION: usize = 1;
}
pub(crate) mod ho {
    pub const POINTS: usize = 0;
    pub const TYPE: usize = 1;
    pub const TAP: usize = 2;
    pub const SIZE: usize = 3;
    pub const EXTENT: usize = 4;
    pub const DIAMETER: usize = 5;
    pub const DEPTH: usize = 6;
    pub const HEAD: usize = 7;
    pub const CB_DEPTH: usize = 8;
    pub const CS_ANGLE: usize = 9;
    pub const TIP: usize = 10;
    pub const FLIP: usize = 11;
    /// Not a field: the bore of a tapped or clearance hole, from the thread table.
    pub const BORE: usize = 12;
}
pub(crate) mod rp {
    pub const OBJECTS: usize = 0;
    pub const DIR1: usize = 1;
    pub const QTY1: usize = 2;
    pub const SPACING1: usize = 3;
    pub const SYMMETRIC: usize = 4;
    pub const DIR2: usize = 5;
    pub const QTY2: usize = 6;
    pub const SPACING2: usize = 7;
}
pub(crate) mod cp {
    pub const OBJECTS: usize = 0;
    pub const AXIS: usize = 1;
    pub const QTY: usize = 2;
    pub const ANGLE: usize = 3;
    pub const SYMMETRIC: usize = 4;
}
pub(crate) mod mi {
    pub const OBJECTS: usize = 0;
    pub const PLANE: usize = 1;
}

/// The unit of a parameter the dialog makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Length,
    Angle,
    Count,
}

/// A Sweep, Loft, Hole, pattern or Mirror command. See the [module docs](self).
#[derive(Debug)]
pub struct CreateCommand {
    form: DialogCommand,
    kind: CreateType,
    /// The feature being edited, if this is an edit.
    editing: Option<FeatureId>,
    /// The feature the preview lives in (the edited one, or the one added).
    preview: Option<FeatureId>,
    /// The parameter behind each value field (and [`ho::BORE`]), once one exists.
    params: [Option<ParamId>; 16],
    /// The edited feature as stored: references the dialog could not show as picks, and
    /// settings it does not show (target bodies).
    base: Option<FeatureKind>,
    /// Inputs of the last preview, to skip unchanged frames.
    applied: Option<String>,
    /// Why the last preview could not be built.
    error: Option<String>,
    /// Marker position to restore after editing (the feature is rolled back to).
    restore_marker: Option<usize>,
    /// The dialog's inputs when editing began, to tell an unchanged edit.
    initial: Option<String>,
}

impl CreateCommand {
    /// Whether the Operation is New Component.
    fn new_component(&self) -> bool {
        let field = match self.kind {
            CreateType::Sweep => sw::OPERATION,
            CreateType::Loft => lo::OPERATION,
            _ => return false,
        };
        self.form.choice(field) == super::assemble::NEW_COMPONENT
    }

    /// A new feature of `kind`.
    pub fn new(spec: &'static CommandSpec, kind: CreateType) -> Self {
        Self {
            form: DialogCommand::new(spec),
            kind,
            editing: None,
            preview: None,
            params: [None; 16],
            base: None,
            applied: None,
            error: None,
            restore_marker: None,
            initial: None,
        }
    }

    /// Edit feature `id`, prefilling the dialog from it. Returns `None` if `id` is not a
    /// feature of a type this command builds.
    pub fn edit(
        spec: &'static CommandSpec,
        id: FeatureId,
        doc: &Document,
        regen: &Regeneration,
    ) -> Option<Self> {
        let feature = &doc.feature(id)?.feature;
        let kind = CreateType::for_command(CreateType::command_for(&feature.kind)?)?;
        let mut cmd = Self::new(spec, kind);
        cmd.editing = Some(id);
        cmd.preview = Some(id);
        cmd.base = Some(feature.kind.clone());
        let expression = |p: ParamId| {
            doc.parameters()
                .get(p)
                .map(|p| p.expression.clone())
                .unwrap_or_default()
        };
        match &feature.kind {
            FeatureKind::Sweep(s) => {
                cmd.show_profiles(sw::PROFILE, &s.profiles, regen);
                let path = s
                    .path
                    .iter()
                    .map(|c| design::sketch_entity_ref(c.sketch, c.curve))
                    .collect();
                cmd.form.set_picked(sw::PATH, path, None);
                cmd.form.set_choice(
                    sw::ORIENTATION,
                    usize::from(s.orientation == SweepOrientation::Parallel),
                );
                cmd.form
                    .set_choice(sw::OPERATION, operation_index(s.operation));
            }
            FeatureKind::Loft(l) => {
                cmd.show_profiles(lo::PROFILES, &l.sections, regen);
                cmd.form
                    .set_choice(lo::OPERATION, operation_index(l.operation));
            }
            FeatureKind::Hole(h) => {
                let picks: Vec<EntityRef> = h.positions.iter().filter_map(point_entity).collect();
                let hidden = h.positions.len() - picks.len();
                cmd.form.set_picked(
                    ho::POINTS,
                    picks,
                    (hidden > 0).then(|| format!("{} stored point(s)", h.positions.len())),
                );
                match &h.kind {
                    HoleKind::Simple => cmd.form.set_choice(ho::TYPE, 0),
                    HoleKind::Counterbore { diameter, depth } => {
                        cmd.form.set_choice(ho::TYPE, 1);
                        cmd.set_param(ho::HEAD, *diameter, &expression(*diameter));
                        cmd.set_param(ho::CB_DEPTH, *depth, &expression(*depth));
                    }
                    HoleKind::Countersink { diameter, angle } => {
                        cmd.form.set_choice(ho::TYPE, 2);
                        cmd.set_param(ho::HEAD, *diameter, &expression(*diameter));
                        cmd.set_param(ho::CS_ANGLE, *angle, &expression(*angle));
                    }
                }
                match &h.tap {
                    Some(spec) => {
                        cmd.form.set_choice(ho::TAP, 2);
                        cmd.form.set_choice(ho::SIZE, size_index(&spec.designation));
                        cmd.params[ho::BORE] = Some(h.diameter);
                    }
                    None => {
                        cmd.set_param(ho::DIAMETER, h.diameter, &expression(h.diameter));
                    }
                }
                match &h.extent {
                    HoleExtent::Distance { depth } => {
                        cmd.set_param(ho::DEPTH, *depth, &expression(*depth));
                    }
                    HoleExtent::ThroughAll => cmd.form.set_choice(ho::EXTENT, 1),
                    HoleExtent::ToObject { .. } => {}
                }
                cmd.set_param(ho::TIP, h.tip_angle, &expression(h.tip_angle));
                cmd.form.set_toggle(ho::FLIP, h.flip);
            }
            FeatureKind::RectangularPattern(p) => {
                cmd.show_target(rp::OBJECTS, &p.target);
                cmd.show_direction(rp::DIR1, rp::QTY1, rp::SPACING1, &p.first, doc);
                cmd.form.set_toggle(rp::SYMMETRIC, p.first.symmetric);
                if let Some(second) = &p.second {
                    cmd.show_direction(rp::DIR2, rp::QTY2, rp::SPACING2, second, doc);
                }
            }
            FeatureKind::CircularPattern(p) => {
                cmd.show_target(cp::OBJECTS, &p.target);
                cmd.show_axis(cp::AXIS, &p.axis);
                cmd.set_param(cp::QTY, p.count, &expression(p.count));
                cmd.set_param(cp::ANGLE, p.angle, &expression(p.angle));
                cmd.form.set_toggle(cp::SYMMETRIC, p.symmetric);
            }
            FeatureKind::Mirror(m) => {
                cmd.show_target(mi::OBJECTS, &m.target);
                let plane = plane_entity(&m.plane, regen);
                let hidden = plane.is_none();
                cmd.form.set_picked(
                    mi::PLANE,
                    plane.into_iter().collect(),
                    hidden.then(|| "stored plane".to_owned()),
                );
            }
            _ => return None,
        }
        Some(cmd)
    }

    /// The dialog's fields.
    pub fn form_mut(&mut self) -> &mut DialogCommand {
        &mut self.form
    }

    fn set_param(&mut self, field: usize, param: ParamId, expression: &str) {
        self.params[field] = Some(param);
        self.form.set_text(field, expression);
    }

    fn show_profiles(&mut self, field: usize, profiles: &[ProfileRef], regen: &Regeneration) {
        let picks: Vec<EntityRef> = profiles
            .iter()
            .filter_map(|r| {
                let g = regen.sketches.get(&r.sketch)?;
                let region = g.find_region(r)?;
                let i = g.regions.iter().position(|x| std::ptr::eq(x, region))?;
                Some(design::profile_ref(r.sketch, i))
            })
            .collect();
        // Profiles are an ordered list (loft sections): keep them all or none.
        if picks.len() == profiles.len() {
            self.form.set_picked(field, picks, None);
        } else {
            let label = format!("{} stored profile(s)", profiles.len());
            self.form.set_picked(field, Vec::new(), Some(label));
        }
    }

    fn show_target(&mut self, field: usize, target: &PatternTarget) {
        let (picks, label) = match target {
            PatternTarget::Bodies(ids) => (
                ids.iter()
                    .map(|b| EntityRef::new(EntityKind::Body, design::body_node(*b)))
                    .collect(),
                None,
            ),
            PatternTarget::Features(ids) => (
                ids.iter()
                    .map(|f| EntityRef::new(EntityKind::Feature, design::feature_node(*f)))
                    .collect(),
                None,
            ),
            PatternTarget::Faces(faces) => {
                (Vec::new(), Some(format!("{} stored face(s)", faces.len())))
            }
        };
        self.form.set_picked(field, picks, label);
    }

    fn show_axis(&mut self, field: usize, axis: &AxisRef) {
        let pick = axis_entity(axis);
        let hidden = pick.is_none();
        self.form.set_picked(
            field,
            pick.into_iter().collect(),
            hidden.then(|| "stored axis".to_owned()),
        );
    }

    fn show_direction(
        &mut self,
        axis: usize,
        count: usize,
        spacing: usize,
        d: &PatternDirection,
        doc: &Document,
    ) {
        let expression = |p: ParamId| {
            doc.parameters()
                .get(p)
                .map(|p| p.expression.clone())
                .unwrap_or_default()
        };
        self.show_axis(axis, &d.axis);
        self.set_param(count, d.count, &expression(d.count));
        self.set_param(spacing, d.spacing, &expression(d.spacing));
    }

    fn label(&self) -> String {
        if self.editing.is_some() {
            format!("Edit {}", self.kind.name())
        } else {
            self.kind.name().to_owned()
        }
    }

    /// The parameter for value field `field`, created or updated from its text.
    fn param(&mut self, doc: &mut Document, field: usize, unit: Unit) -> Result<ParamId, String> {
        let text = self.form.text(field).trim().to_owned();
        self.param_from(doc, field, &text, unit)
    }

    /// The parameter in slot `slot`, created or updated to `text`.
    fn param_from(
        &mut self,
        doc: &mut Document,
        slot: usize,
        text: &str,
        unit: Unit,
    ) -> Result<ParamId, String> {
        match self.params[slot] {
            Some(p) => {
                let same = doc
                    .parameters()
                    .get(p)
                    .is_some_and(|x| x.expression == text);
                if !same {
                    doc.set_parameter_expression(p, text)
                        .map_err(|e| e.to_string())?;
                }
                Ok(p)
            }
            None => {
                let p = match unit {
                    Unit::Length => doc.length(text),
                    Unit::Angle => doc.angle(text),
                    Unit::Count => doc.count(text),
                }
                .map_err(|e| e.to_string())?;
                self.params[slot] = Some(p);
                Ok(p)
            }
        }
    }

    /// Profiles picked in `field`, or the stored ones while the field keeps them.
    fn profiles(
        &self,
        regen: &Regeneration,
        field: usize,
        stored: impl FnOnce(&FeatureKind) -> Option<Vec<ProfileRef>>,
    ) -> Vec<ProfileRef> {
        if self.form.keeps_existing(field) {
            return self.base.as_ref().and_then(stored).unwrap_or_default();
        }
        self.form
            .picked(field)
            .iter()
            .filter_map(|e| {
                let (sketch, region) = design::profile_of(*e)?;
                Some(
                    regen
                        .sketches
                        .get(&sketch)?
                        .regions
                        .get(region)?
                        .reference
                        .clone(),
                )
            })
            .collect()
    }

    /// The pattern or mirror target picked in `field`.
    fn target(&self, field: usize) -> Result<PatternTarget, String> {
        if self.form.keeps_existing(field) {
            let stored = match &self.base {
                Some(FeatureKind::RectangularPattern(p)) => Some(&p.target),
                Some(FeatureKind::CircularPattern(p)) => Some(&p.target),
                Some(FeatureKind::Mirror(m)) => Some(&m.target),
                _ => None,
            };
            if let Some(t) = stored {
                return Ok(t.clone());
            }
        }
        let picks = self.form.picked(field);
        let bodies: Vec<_> = picks
            .iter()
            .filter(|e| e.kind == EntityKind::Body)
            .filter_map(|e| design::node_body(e.id))
            .collect();
        let features: Vec<_> = picks
            .iter()
            .filter(|e| e.kind == EntityKind::Feature)
            .filter_map(|e| design::node_feature(e.id))
            .collect();
        match (bodies.is_empty(), features.is_empty()) {
            (true, true) => Err("Select bodies, or features in the timeline".into()),
            (false, true) => Ok(PatternTarget::Bodies(bodies)),
            (true, false) => Ok(PatternTarget::Features(features)),
            (false, false) => Err("Select either bodies or features, not both".into()),
        }
    }

    /// The axis picked in `field`, or the stored one while the field keeps it.
    fn axis(
        &self,
        cx: &CommandContext<'_>,
        field: usize,
        stored: Option<&AxisRef>,
    ) -> Result<Option<AxisRef>, String> {
        match self.form.picked(field).first() {
            Some(e) => axis_ref(*e, cx.document, cx.regen)
                .map(Some)
                .ok_or_else(|| "The direction must be an origin axis or a sketch line".into()),
            None if self.form.keeps_existing(field) => Ok(stored.cloned()),
            None => Ok(None),
        }
    }

    /// Build the feature definition from the dialog.
    fn build(&mut self, cx: &mut CommandContext<'_>) -> Result<FeatureKind, String> {
        let operation = |i: usize| OPERATIONS[i.min(3)];
        match self.kind {
            CreateType::Sweep => {
                let profiles = self.profiles(cx.regen, sw::PROFILE, |b| match b {
                    FeatureKind::Sweep(s) => Some(s.profiles.clone()),
                    _ => None,
                });
                if profiles.is_empty() {
                    return Err("Select a profile".into());
                }
                let mut path = Vec::new();
                for e in self.form.picked(sw::PATH) {
                    let (sketch, curve) =
                        design::sketch_entity_of(*e).ok_or("Select sketch curves as the path")?;
                    if is_point(cx.regen, sketch, curve) {
                        return Err("The path must be sketch curves, not points".into());
                    }
                    path.push(SketchCurveRef { sketch, curve });
                }
                if path.is_empty() {
                    return Err("Select a path".into());
                }
                Ok(FeatureKind::Sweep(SweepFeature {
                    profiles,
                    path,
                    orientation: if self.form.choice(sw::ORIENTATION) == 1 {
                        SweepOrientation::Parallel
                    } else {
                        SweepOrientation::Perpendicular
                    },
                    operation: operation(self.form.choice(sw::OPERATION)),
                    targets: self.base_targets(),
                }))
            }
            CreateType::Loft => {
                let sections = self.profiles(cx.regen, lo::PROFILES, |b| match b {
                    FeatureKind::Loft(l) => Some(l.sections.clone()),
                    _ => None,
                });
                if sections.len() < 2 {
                    return Err("Select at least two profiles".into());
                }
                Ok(FeatureKind::Loft(LoftFeature {
                    sections,
                    operation: operation(self.form.choice(lo::OPERATION)),
                    targets: self.base_targets(),
                }))
            }
            CreateType::Hole => self.build_hole(cx),
            CreateType::RectangularPattern => {
                let target = self.target(rp::OBJECTS)?;
                let stored = match &self.base {
                    Some(FeatureKind::RectangularPattern(p)) => Some(p.clone()),
                    _ => None,
                };
                let first_axis = self
                    .axis(cx, rp::DIR1, stored.as_ref().map(|p| &p.first.axis))?
                    .ok_or("Select a direction")?;
                let first = PatternDirection {
                    axis: first_axis,
                    count: self.param(cx.document, rp::QTY1, Unit::Count)?,
                    spacing: self.param(cx.document, rp::SPACING1, Unit::Length)?,
                    symmetric: self.form.toggle(rp::SYMMETRIC),
                };
                let second_stored = stored.as_ref().and_then(|p| p.second.as_ref());
                let second = match self.axis(cx, rp::DIR2, second_stored.map(|d| &d.axis))? {
                    Some(axis) => Some(PatternDirection {
                        axis,
                        count: self.param(cx.document, rp::QTY2, Unit::Count)?,
                        spacing: self.param(cx.document, rp::SPACING2, Unit::Length)?,
                        symmetric: self.form.toggle(rp::SYMMETRIC),
                    }),
                    None => None,
                };
                Ok(FeatureKind::RectangularPattern(RectangularPatternFeature {
                    target,
                    first,
                    second,
                }))
            }
            CreateType::CircularPattern => {
                let target = self.target(cp::OBJECTS)?;
                let stored = match &self.base {
                    Some(FeatureKind::CircularPattern(p)) => Some(p.axis.clone()),
                    _ => None,
                };
                let axis = self
                    .axis(cx, cp::AXIS, stored.as_ref())?
                    .ok_or("Select an axis")?;
                Ok(FeatureKind::CircularPattern(CircularPatternFeature {
                    target,
                    axis,
                    count: self.param(cx.document, cp::QTY, Unit::Count)?,
                    angle: self.param(cx.document, cp::ANGLE, Unit::Angle)?,
                    symmetric: self.form.toggle(cp::SYMMETRIC),
                }))
            }
            CreateType::Mirror => {
                let target = self.target(mi::OBJECTS)?;
                let plane = match self.form.picked(mi::PLANE).first() {
                    Some(e) => plane_ref(*e, cx.document, cx.regen)
                        .ok_or("The mirror plane must be a plane or a flat face")?,
                    None => match &self.base {
                        Some(FeatureKind::Mirror(m)) if self.form.keeps_existing(mi::PLANE) => {
                            m.plane.clone()
                        }
                        _ => return Err("Select a mirror plane".into()),
                    },
                };
                Ok(FeatureKind::Mirror(MirrorFeature { target, plane }))
            }
        }
    }

    fn build_hole(&mut self, cx: &mut CommandContext<'_>) -> Result<FeatureKind, String> {
        let stored = match &self.base {
            Some(FeatureKind::Hole(h)) => Some(h.clone()),
            _ => None,
        };
        let (face, positions) = match &stored {
            Some(h) if self.form.keeps_existing(ho::POINTS) => {
                (h.face.clone(), h.positions.clone())
            }
            _ => {
                let mut positions = Vec::new();
                let mut sketch_of_holes = None;
                for e in self.form.picked(ho::POINTS) {
                    let (sketch, entity) =
                        design::sketch_entity_of(*e).ok_or("Select sketch points")?;
                    let point = hole_point(cx.regen, sketch, entity)
                        .ok_or("Select sketch points or circles")?;
                    if sketch_of_holes.is_some_and(|s| s != sketch) {
                        return Err("Select points of one sketch".into());
                    }
                    sketch_of_holes = Some(sketch);
                    positions.push(PointRef::SketchPoint { sketch, point });
                }
                let sketch = sketch_of_holes.ok_or("Select sketch points")?;
                let face = match cx.document.feature(sketch).map(|n| &n.feature.kind) {
                    Some(FeatureKind::Sketch(d)) => d.plane.clone(),
                    _ => return Err("The points' sketch is missing".into()),
                };
                (face, positions)
            }
        };
        let kind = match self.form.choice(ho::TYPE) {
            1 => HoleKind::Counterbore {
                diameter: self.param(cx.document, ho::HEAD, Unit::Length)?,
                depth: self.param(cx.document, ho::CB_DEPTH, Unit::Length)?,
            },
            2 => HoleKind::Countersink {
                diameter: self.param(cx.document, ho::HEAD, Unit::Length)?,
                angle: self.param(cx.document, ho::CS_ANGLE, Unit::Angle)?,
            },
            _ => HoleKind::Simple,
        };
        // Tapped and clearance holes take their bore from the thread table.
        let size = threads::SIZES
            .get(self.form.choice(ho::SIZE))
            .ok_or("Pick a thread size")?;
        let (diameter, tap) = match self.form.choice(ho::TAP) {
            0 => (self.param(cx.document, ho::DIAMETER, Unit::Length)?, None),
            tap => {
                let bore = if tap == 2 {
                    size.tap_drill
                } else {
                    size.clearance
                };
                let text = format!("{bore:.4} mm");
                let p = self.param_from(cx.document, ho::BORE, &text, Unit::Length)?;
                let spec = (tap == 2).then(|| ThreadSpec {
                    standard: size.standard,
                    designation: size.designation.to_owned(),
                    class: stored
                        .as_ref()
                        .and_then(|h| h.tap.as_ref())
                        .map_or_else(|| "6H".to_owned(), |t| t.class.clone()),
                    modeled: false,
                });
                (p, spec)
            }
        };
        let extent = match self.form.choice(ho::EXTENT) {
            1 => HoleExtent::ThroughAll,
            _ => match &stored {
                // A to-object extent the dialog cannot show stays while "Distance" is.
                Some(HoleFeature {
                    extent: e @ HoleExtent::ToObject { .. },
                    ..
                }) => e.clone(),
                _ => HoleExtent::Distance {
                    depth: self.param(cx.document, ho::DEPTH, Unit::Length)?,
                },
            },
        };
        Ok(FeatureKind::Hole(HoleFeature {
            face,
            positions,
            kind,
            diameter,
            extent,
            tip_angle: self.param(cx.document, ho::TIP, Unit::Angle)?,
            targets: stored.map(|h| h.targets).unwrap_or_default(),
            tap,
            flip: self.form.toggle(ho::FLIP),
        }))
    }

    /// Target bodies of the edited sweep or loft (the dialog does not show them).
    fn base_targets(&self) -> Vec<c360_model::BodyId> {
        match &self.base {
            Some(FeatureKind::Sweep(s)) => s.targets.clone(),
            Some(FeatureKind::Loft(l)) => l.targets.clone(),
            _ => Vec::new(),
        }
    }

    /// Bring the preview feature up to date with the dialog.
    fn sync_preview(&mut self, cx: &mut CommandContext<'_>) {
        if self.form.validate_inputs(cx.design).is_err() {
            return;
        }
        let key = self.form.inputs_key();
        if self.applied.as_deref() == Some(key.as_str()) {
            return;
        }
        self.applied = Some(key);
        let kind = match self.build(cx) {
            Ok(kind) => kind,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let result = match self.preview {
            Some(id) => match cx.document.feature(id) {
                Some(node) => {
                    let mut feature = node.feature.clone();
                    feature.kind = kind;
                    cx.document.update_feature(id, feature)
                }
                None => Err(c360_model::ModelError::FeatureNotFound(id)),
            },
            None => cx
                .document
                .add_feature(Feature {
                    name: String::new(),
                    component: cx.document.active_component(),
                    kind,
                })
                .map(|id| {
                    self.preview = Some(id);
                }),
        };
        self.error = result.err().map(|e| e.to_string());
    }

    /// The preview feature's state in the last regeneration.
    fn health(&self, design: &DesignView) -> Option<(Health, Option<String>)> {
        let id = self.preview?;
        design
            .timeline
            .iter()
            .find(|f| f.id == id)
            .map(|f| (f.health, f.message.clone()))
    }

    /// Delete parameters this command created that the final feature does not use.
    fn drop_unused_params(&self, doc: &mut Document) {
        let used = self
            .preview
            .and_then(|id| doc.feature(id))
            .map(|n| n.feature.parameters())
            .unwrap_or_default();
        for p in self.params.iter().flatten() {
            if !used.contains(p) {
                let _ = doc.delete_parameter(*p);
            }
        }
    }
}

/// The index of a thread size in the Size list (M6x1 if unknown).
fn size_index(designation: &str) -> usize {
    let found = threads::find(designation).map(|f| f.designation);
    threads::SIZES
        .iter()
        .position(|s| Some(s.designation) == found)
        .unwrap_or(6)
}

fn is_point(regen: &Regeneration, sketch: FeatureId, entity: SketchEntityId) -> bool {
    let Some(g) = regen.sketches.get(&sketch) else {
        return false;
    };
    g.entities
        .get(&entity)
        .and_then(|e| g.sketch.entity(*e))
        .is_some_and(|e| matches!(e.kind, SketchKind::Point { .. }))
}

/// The point a hole goes at for a picked sketch point, circle or arc (its centre).
fn hole_point(
    regen: &Regeneration,
    sketch: FeatureId,
    entity: SketchEntityId,
) -> Option<SketchEntityId> {
    let g = regen.sketches.get(&sketch)?;
    let solver = *g.entities.get(&entity)?;
    match &g.sketch.entity(solver)?.kind {
        SketchKind::Point { .. } => Some(entity),
        SketchKind::Circle { center, .. } | SketchKind::Arc { center, .. } => {
            g.document_id(*center)
        }
        _ => None,
    }
}

/// The pick that shows a stored hole position, if it can be shown.
fn point_entity(p: &PointRef) -> Option<EntityRef> {
    match p {
        PointRef::SketchPoint { sketch, point } => Some(design::sketch_entity_ref(*sketch, *point)),
        _ => None,
    }
}

/// The plane a pick names: an origin or construction plane, or a body face.
fn plane_ref(e: EntityRef, doc: &Document, regen: &Regeneration) -> Option<PlaneRef> {
    if e.kind == EntityKind::Face {
        let (body, face) = design::topo_of(e)?;
        return regen
            .face_ref(body, c360_topology::FaceId::new(face))
            .map(PlaneRef::Face);
    }
    if e.kind != EntityKind::Construction {
        return None;
    }
    if let Some(OriginItem::Plane(plane)) = design::origin_item(e.id) {
        return Some(PlaneRef::Origin {
            component: doc.active_component(),
            plane,
        });
    }
    let f = design::node_feature(e.id)?;
    matches!(
        doc.feature(f).map(|n| &n.feature.kind),
        Some(FeatureKind::ConstructionPlane(_))
    )
    .then_some(PlaneRef::Construction(f))
}

/// The pick that shows a stored plane, if it can be shown.
fn plane_entity(plane: &PlaneRef, regen: &Regeneration) -> Option<EntityRef> {
    match plane {
        PlaneRef::Origin { plane, .. } => Some(EntityRef::new(
            EntityKind::Construction,
            design::origin_node(OriginItem::Plane(*plane)),
        )),
        PlaneRef::Construction(f) => Some(EntityRef::new(
            EntityKind::Construction,
            design::feature_node(*f),
        )),
        PlaneRef::Face(t) => match regen.resolve_face(t) {
            Some((body, face, false)) => {
                Some(design::topo_ref(EntityKind::Face, body, face.index()))
            }
            _ => None,
        },
    }
}

impl Command for CreateCommand {
    fn spec(&self) -> &'static CommandSpec {
        self.form.spec()
    }

    fn begin(&mut self, cx: &mut CommandContext<'_>) {
        cx.document.begin_group(&self.label());
        if let Some(id) = self.editing {
            // Roll back to just after the feature, as Fusion does while editing.
            let marker = cx.document.marker();
            if let Some(i) = cx.document.timeline().iter().position(|f| *f == id)
                && marker != i + 1
            {
                self.restore_marker = Some(marker);
                let _ = cx.document.set_marker(i + 1);
            }
            cx.selection.clear();
            for e in self.form.picked(0).to_vec() {
                cx.selection.pick(e, PickMode::Add);
            }
            self.applied = Some(self.form.inputs_key());
            self.initial = self.applied.clone();
        } else if self.kind == CreateType::Sweep
            && let Some(only) = preselected_profile(cx)
        {
            cx.selection.clear();
            cx.selection.pick(only, PickMode::Add);
        }
        self.form.begin(cx);
        self.sync_preview(cx);
    }

    fn update(&mut self, ui: &mut egui::Ui, cx: &mut CommandContext<'_>) {
        self.form.update(ui, cx);
        self.sync_preview(cx);
        if let Some(e) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, sentence(e));
        } else if let Some((Health::Error | Health::Warning, Some(message))) =
            self.health(cx.design)
        {
            ui.colored_label(ui.visuals().warn_fg_color, sentence(&message));
        }
    }

    fn hint(&self) -> String {
        self.form.hint()
    }

    fn validate(&self, design: &DesignView) -> Result<(), CommandError> {
        self.form.validate_inputs(design)?;
        if let Some(e) = &self.error {
            return Err(CommandError::Unavailable(e.clone()));
        }
        match self.health(design) {
            Some((Health::Error, message)) => Err(CommandError::Unavailable(
                message.map_or_else(|| "The feature fails to compute".into(), |m| sentence(&m)),
            )),
            None => Err(CommandError::Unavailable("Nothing to create yet".into())),
            _ => Ok(()),
        }
    }

    fn commit(&mut self, cx: &mut CommandContext<'_>) -> Result<(), CommandError> {
        self.form.sync_selection(cx);
        self.sync_preview(cx);
        if cx.document.revision() != cx.regen.revision {
            return Err(CommandError::Unavailable(
                "Updating the preview, try again".into(),
            ));
        }
        if self.editing.is_some() && self.initial.as_deref() == Some(&self.form.inputs_key()) {
            cx.document.abort_group();
            DialogCommand::release_selection(cx);
            return Ok(());
        }
        self.validate(cx.design)?;
        self.drop_unused_params(cx.document);
        if self.new_component()
            && let Some(id) = self.preview
            && let Err(e) = super::assemble::into_new_component(cx.document, id)
        {
            return Err(CommandError::Unavailable(sentence(&e.to_string())));
        }
        if let Some(marker) = self.restore_marker.take() {
            let _ = cx
                .document
                .set_marker(marker.min(cx.document.timeline().len()));
        }
        cx.document.end_group();
        let name = self
            .preview
            .and_then(|id| cx.document.feature(id))
            .map(|n| n.feature.name.clone())
            .unwrap_or_default();
        *cx.message = Some(if self.editing.is_some() {
            format!("Edited {name}")
        } else {
            format!("Created {name}")
        });
        DialogCommand::release_selection(cx);
        Ok(())
    }

    fn cancel(&mut self, cx: &mut CommandContext<'_>) {
        cx.document.abort_group();
        DialogCommand::release_selection(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::registry;
    use crate::shell::Shell;
    use crate::shell::tests::box_document;
    use c360_core_math::Tolerance;
    use c360_kernel::{ModelingKernel, RustKernel};
    use c360_model::feature::PlaneDefinition;
    use c360_model::naming::{OriginAxis, OriginPlane};
    use c360_model::sketch::SketchData;
    use std::f64::consts::PI;

    fn with_cx<T>(shell: &mut Shell, f: impl FnOnce(&mut CommandContext<'_>) -> T) -> T {
        let mut message = None;
        let out = f(&mut CommandContext {
            regen: &shell.regen,
            design: &shell.design,
            document: &mut shell.document,
            selection: &mut shell.selection,
            message: &mut message,
        });
        shell.sync();
        out
    }

    fn volume(shell: &Shell) -> f64 {
        shell
            .regen
            .bodies
            .iter()
            .map(|b| {
                RustKernel
                    .mass_properties(&b.solid, Tolerance::DEFAULT)
                    .unwrap()
                    .volume
            })
            .sum()
    }

    fn start(shell: &mut Shell, id: &str) -> CreateCommand {
        let spec = registry::find(id).unwrap();
        let mut cmd = CreateCommand::new(spec, CreateType::for_command(id).unwrap());
        with_cx(shell, |cx| cmd.begin(cx));
        cmd
    }

    /// Pick `picks` into field `field` and refresh the preview.
    fn pick(shell: &mut Shell, cmd: &mut CreateCommand, field: usize, picks: &[EntityRef]) {
        with_cx(shell, |cx| {
            cmd.form.focus(field, cx);
            cx.selection.clear();
            for e in picks {
                cx.selection.pick(*e, PickMode::Add);
            }
            cmd.form.sync_selection(cx);
            cmd.sync_preview(cx);
        });
    }

    fn refresh(shell: &mut Shell, cmd: &mut CreateCommand) {
        with_cx(shell, |cx| cmd.sync_preview(cx));
    }

    fn add(doc: &mut Document, kind: FeatureKind) -> FeatureId {
        doc.add_feature(Feature {
            name: String::new(),
            component: doc.root_component(),
            kind,
        })
        .unwrap()
    }

    /// The 40 × 10 × 20 box (x 0..40, y 0..10, z −20..0) with a sketch of `points` on
    /// its top face (sketch y runs along −Z).
    fn box_with_points(points: &[[f64; 2]]) -> (Shell, FeatureId, Vec<EntityRef>) {
        let mut doc = box_document();
        let distance = doc.length("10 mm").unwrap();
        let ground = PlaneRef::Origin {
            component: doc.root_component(),
            plane: OriginPlane::XZ,
        };
        let top = add(
            &mut doc,
            FeatureKind::ConstructionPlane(PlaneDefinition::Offset {
                plane: ground,
                distance,
            }),
        );
        let mut data = SketchData::new(PlaneRef::Construction(top));
        let ids: Vec<_> = points.iter().map(|p| data.add_point(p[0], p[1])).collect();
        let sketch = add(&mut doc, FeatureKind::Sketch(data));
        let picks = ids
            .into_iter()
            .map(|p| design::sketch_entity_ref(sketch, p))
            .collect();
        (Shell::new(doc, "Test"), sketch, picks)
    }

    #[test]
    fn thread_sizes_in_the_dialog_follow_the_table() {
        let names: Vec<&str> = threads::SIZES.iter().map(|s| s.designation).collect();
        assert_eq!(registry::THREAD_SIZES, names.as_slice());
        assert_eq!(threads::SIZES[size_index("M6x1")].designation, "M6x1");
    }

    #[test]
    fn hole_previews_at_sketch_points_and_edits_from_the_timeline() {
        let (mut shell, _, points) = box_with_points(&[[10.0, 10.0], [30.0, 10.0]]);
        let full = volume(&shell);
        let mut cmd = start(&mut shell, "hole");
        pick(&mut shell, &mut cmd, ho::POINTS, &points);
        cmd.form_mut().set_choice(ho::EXTENT, 1);
        refresh(&mut shell, &mut cmd);
        assert!(cmd.error.is_none(), "{:?}", cmd.error);
        let removed = 2.0 * PI * 9.0 * 10.0;
        assert!(
            (full - volume(&shell) - removed).abs() < 0.5,
            "{}",
            volume(&shell)
        );

        // Tapped M8: the bore is the 6.75 mm tap drill.
        cmd.form_mut().set_choice(ho::TAP, 2);
        cmd.form_mut().set_choice(ho::SIZE, size_index("M8x1.25"));
        refresh(&mut shell, &mut cmd);
        let removed = 2.0 * PI * 3.375 * 3.375 * 10.0;
        assert!(
            (full - volume(&shell) - removed).abs() < 0.5,
            "{}",
            volume(&shell)
        );
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        let id = *shell.document.timeline().last().unwrap();

        let spec = registry::find("hole").unwrap();
        let mut edit = CreateCommand::edit(spec, id, &shell.document, &shell.regen).unwrap();
        assert_eq!(edit.form_mut().picked(ho::POINTS), points.as_slice());
        assert_eq!(edit.form_mut().choice(ho::TAP), 2);
        assert_eq!(
            threads::SIZES[edit.form_mut().choice(ho::SIZE)].designation,
            "M8x1.25"
        );
        with_cx(&mut shell, |cx| edit.begin(cx));
        edit.form_mut().set_choice(ho::TAP, 0);
        edit.form_mut().set_text(ho::DIAMETER, "4 mm");
        refresh(&mut shell, &mut edit);
        with_cx(&mut shell, |cx| edit.commit(cx)).unwrap();
        let removed = 2.0 * PI * 4.0 * 10.0;
        assert!(
            (full - volume(&shell) - removed).abs() < 0.5,
            "{}",
            volume(&shell)
        );
        assert!(shell.document.undo().unwrap());
        shell.sync();
        let removed = 2.0 * PI * 3.375 * 3.375 * 10.0;
        assert!(
            (full - volume(&shell) - removed).abs() < 0.5,
            "one undo step"
        );
    }

    #[test]
    fn rectangular_pattern_of_a_hole_picked_in_the_timeline() {
        let (mut shell, _, points) = box_with_points(&[[5.0, 10.0]]);
        let full = volume(&shell);
        let mut hole = start(&mut shell, "hole");
        pick(&mut shell, &mut hole, ho::POINTS, &points);
        hole.form_mut().set_choice(ho::EXTENT, 1);
        refresh(&mut shell, &mut hole);
        with_cx(&mut shell, |cx| hole.commit(cx)).unwrap();
        let hole_id = *shell.document.timeline().last().unwrap();

        let mut cmd = start(&mut shell, "rectangular_pattern");
        let feature = EntityRef::new(EntityKind::Feature, design::feature_node(hole_id));
        pick(&mut shell, &mut cmd, rp::OBJECTS, &[feature]);
        let x = axis_entity(&AxisRef::Origin {
            component: shell.document.root_component(),
            axis: OriginAxis::X,
        })
        .unwrap();
        pick(&mut shell, &mut cmd, rp::DIR1, &[x]);
        cmd.form_mut().set_text(rp::SPACING1, "10 mm");
        refresh(&mut shell, &mut cmd);
        assert!(cmd.error.is_none(), "{:?}", cmd.error);
        let one = PI * 9.0 * 10.0;
        assert!(
            (full - volume(&shell) - 3.0 * one).abs() < 0.5,
            "{}",
            volume(&shell)
        );
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        assert_eq!(shell.regen.bodies.len(), 1);

        // Editing from the timeline shows the patterned feature as picked.
        let pattern = *shell.document.timeline().last().unwrap();
        let spec = registry::find("rectangular_pattern").unwrap();
        let mut edit = CreateCommand::edit(spec, pattern, &shell.document, &shell.regen).unwrap();
        with_cx(&mut shell, |cx| edit.begin(cx));
        edit.form_mut().set_text(rp::SPACING1, "12 mm");
        refresh(&mut shell, &mut edit);
        with_cx(&mut shell, |cx| {
            edit.form.sync_selection(cx);
            edit.sync_preview(cx);
        });
        assert_eq!(
            edit.form.picked(rp::OBJECTS),
            [feature],
            "kept across regenerations"
        );
        with_cx(&mut shell, |cx| edit.cancel(cx));

        // Bodies and features cannot be mixed.
        let mut bad = start(&mut shell, "circular_pattern");
        let body = EntityRef::new(
            EntityKind::Body,
            design::body_node(shell.regen.bodies[0].id),
        );
        pick(&mut shell, &mut bad, cp::OBJECTS, &[body, feature]);
        let y = axis_entity(&AxisRef::Origin {
            component: shell.document.root_component(),
            axis: OriginAxis::Y,
        })
        .unwrap();
        pick(&mut shell, &mut bad, cp::AXIS, &[y]);
        assert!(bad.error.is_some());
        with_cx(&mut shell, |cx| bad.cancel(cx));
    }

    #[test]
    fn mirror_and_circular_pattern_copy_bodies() {
        let mut shell = Shell::new(box_document(), "Test");
        let body = EntityRef::new(
            EntityKind::Body,
            design::body_node(shell.regen.bodies[0].id),
        );
        let yz = EntityRef::new(
            EntityKind::Construction,
            design::origin_node(OriginItem::Plane(OriginPlane::YZ)),
        );
        let mut cmd = start(&mut shell, "mirror");
        pick(&mut shell, &mut cmd, mi::OBJECTS, &[body]);
        pick(&mut shell, &mut cmd, mi::PLANE, &[yz]);
        assert!(cmd.error.is_none(), "{:?}", cmd.error);
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        assert_eq!(shell.regen.bodies.len(), 2);
        let b = shell.regen.bodies[1].solid.bounding_box();
        assert!((b.min.x + 40.0).abs() < 1e-9, "{b:?}");

        let mut ring = start(&mut shell, "circular_pattern");
        pick(&mut shell, &mut ring, cp::OBJECTS, &[body]);
        let y = axis_entity(&AxisRef::Origin {
            component: shell.document.root_component(),
            axis: OriginAxis::Y,
        })
        .unwrap();
        pick(&mut shell, &mut ring, cp::AXIS, &[y]);
        ring.form_mut().set_text(cp::QTY, "4");
        refresh(&mut shell, &mut ring);
        assert!(ring.error.is_none(), "{:?}", ring.error);
        with_cx(&mut shell, |cx| ring.commit(cx)).unwrap();
        assert_eq!(shell.regen.bodies.len(), 5);
        let id = *shell.document.timeline().last().unwrap();
        let spec = registry::find("circular_pattern").unwrap();
        let mut edit = CreateCommand::edit(spec, id, &shell.document, &shell.regen).unwrap();
        assert_eq!(edit.form_mut().picked(cp::OBJECTS), [body]);
        assert_eq!(edit.form_mut().picked(cp::AXIS), [y]);
        assert_eq!(edit.form_mut().text(cp::QTY), "4");
    }

    #[test]
    fn sweep_and_loft_from_sketches() {
        let mut doc = Document::new();
        let xy = PlaneRef::Origin {
            component: doc.root_component(),
            plane: OriginPlane::XY,
        };
        let mut profile = SketchData::new(xy.clone());
        profile.add_circle([0.0, 0.0], 2.0);
        let profile = add(&mut doc, FeatureKind::Sketch(profile));
        let mut path = SketchData::new(PlaneRef::Origin {
            component: doc.root_component(),
            plane: OriginPlane::XZ,
        });
        let line = path.add_line([0.0, 0.0], [0.0, -20.0]);
        let path = add(&mut doc, FeatureKind::Sketch(path));
        let distance = doc.length("30 mm").unwrap();
        let far = add(
            &mut doc,
            FeatureKind::ConstructionPlane(PlaneDefinition::Offset {
                plane: xy,
                distance,
            }),
        );
        let mut top = SketchData::new(PlaneRef::Construction(far));
        top.add_rectangle([-4.0, -4.0], [4.0, 4.0]);
        let top = add(&mut doc, FeatureKind::Sketch(top));
        let mut shell = Shell::new(doc, "Test");

        let mut sweep = start(&mut shell, "sweep");
        pick(
            &mut shell,
            &mut sweep,
            sw::PROFILE,
            &[design::profile_ref(profile, 0)],
        );
        pick(
            &mut shell,
            &mut sweep,
            sw::PATH,
            &[design::sketch_entity_ref(path, line)],
        );
        assert!(sweep.error.is_none(), "{:?}", sweep.error);
        let tube = PI * 4.0 * 20.0;
        assert!(
            (volume(&shell) - tube).abs() < 1e-3 * tube,
            "{}",
            volume(&shell)
        );
        with_cx(&mut shell, |cx| sweep.commit(cx)).unwrap();

        let mut loft = start(&mut shell, "loft");
        pick(
            &mut shell,
            &mut loft,
            lo::PROFILES,
            &[design::profile_ref(profile, 0), design::profile_ref(top, 0)],
        );
        assert!(loft.error.is_none(), "{:?}", loft.error);
        with_cx(&mut shell, |cx| loft.commit(cx)).unwrap();
        assert_eq!(shell.regen.bodies.len(), 2);
        let id = *shell.document.timeline().last().unwrap();
        let spec = registry::find("loft").unwrap();
        let edit = CreateCommand::edit(spec, id, &shell.document, &shell.regen).unwrap();
        assert_eq!(edit.form.picked(lo::PROFILES).len(), 2);
    }

    #[test]
    fn mirror_about_a_body_face() {
        use c360_topology::geom::FaceSurface;
        let mut shell = Shell::new(box_document(), "Test");
        let body = &shell.regen.bodies[0];
        let right = body
            .solid
            .faces()
            .find(|(f, face)| match body.solid.face_surface(*f) {
                Some(FaceSurface::Plane(p)) => {
                    let z = p.frame.z.into_inner();
                    let z = if face.same_sense { z } else { -z };
                    z.x > 0.5
                }
                _ => false,
            })
            .map(|(f, _)| design::topo_ref(EntityKind::Face, body.id, f.index()))
            .unwrap();
        let body = EntityRef::new(EntityKind::Body, design::body_node(body.id));
        let mut cmd = start(&mut shell, "mirror");
        pick(&mut shell, &mut cmd, mi::OBJECTS, &[body]);
        pick(&mut shell, &mut cmd, mi::PLANE, &[right]);
        assert!(cmd.error.is_none(), "{:?}", cmd.error);
        with_cx(&mut shell, |cx| cmd.commit(cx)).unwrap();
        let b = shell.regen.bodies[1].solid.bounding_box();
        assert!((b.max.x - 80.0).abs() < 1e-9, "{b:?}");
        let id = *shell.document.timeline().last().unwrap();
        let spec = registry::find("mirror").unwrap();
        let edit = CreateCommand::edit(spec, id, &shell.document, &shell.regen).unwrap();
        assert_eq!(edit.form.picked(mi::PLANE), [right], "the face shows again");
    }
}
