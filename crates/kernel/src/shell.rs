//! Shell (hollow a solid to a wall thickness) and draft (tilt faces for molding).
//!
//! Both are built on [`replace_surfaces`]: shell offsets every face to get the inner
//! (or outer) skin with the same topology, then subtracts; draft rotates faces about
//! their hinge on the neutral plane.

use std::collections::{HashMap, HashSet};

use c360_core_math::{Frame3, Point3, Tolerance, Vector3};
use c360_topology::geom::{Cone, FaceSurface};
use c360_topology::{EntityRef, FaceId, Solid};

use crate::rebuild::{Rebuild, parallel, rebuild_history};
use crate::tweak::replace_surfaces;
use crate::{BooleanOp, DraftSpec, InputRef, KernelError, OpOutput, Origin, ShapeHistory, boolean};

/// `s` moved by `d` along its natural normal (outward from the axis for surfaces of
/// revolution).
pub(crate) fn offset_surface(s: &FaceSurface, d: f64) -> Option<FaceSurface> {
    let positive = |r: f64| (r > 0.0 && r.is_finite()).then_some(r);
    Some(match s.clone() {
        FaceSurface::Plane(p) => FaceSurface::plane(Frame3 {
            origin: p.frame.origin + p.frame.z.into_inner() * d,
            ..p.frame
        }),
        FaceSurface::Cylinder(mut c) => {
            c.radius = positive(c.radius + d)?;
            FaceSurface::Cylinder(c)
        }
        FaceSurface::Sphere(mut c) => {
            c.radius = positive(c.radius + d)?;
            FaceSurface::Sphere(c)
        }
        FaceSurface::Torus(mut c) => {
            c.minor_radius = positive(c.minor_radius + d)?;
            if c.minor_radius >= c.major_radius {
                return None;
            }
            FaceSurface::Torus(c)
        }
        FaceSurface::Cone(mut c) => {
            // Offsetting a cone keeps its angle; the reference circle grows by d / cos a.
            c.radius += d / c.half_angle.cos();
            FaceSurface::Cone(c)
        }
        // Offsetting a free-form surface is not supported yet.
        FaceSurface::Nurbs(_) => return None,
    })
}

/// Hollow `body` to `thickness`, removing `open`. Positive thickness keeps the outside
/// and puts the wall inside; negative grows the wall outward.
pub(crate) fn shell(
    body: &Solid,
    open: &[FaceId],
    thickness: f64,
    tol: &Tolerance,
) -> Result<OpOutput, KernelError> {
    if thickness.is_nan() || thickness.abs() <= tol.linear || !thickness.is_finite() {
        return Err(KernelError::InvalidInput(
            "shell thickness must be non-zero".into(),
        ));
    }
    let open: HashSet<FaceId> = open.iter().copied().collect();
    for f in &open {
        if !body.faces().any(|(g, _)| g == *f) {
            return Err(KernelError::InvalidInput(format!(
                "{f:?} is not a face of the body"
            )));
        }
    }
    // An open face's tangent neighbours would pull away from it when offset, leaving no
    // edge to end the wall on.
    for &f in &open {
        for e in body.face_edges(f) {
            let fs = body.edge_faces(e);
            let Some(&g) = fs.iter().find(|&&g| g != f) else {
                continue;
            };
            if open.contains(&g) {
                continue;
            }
            let edge = body.edge(e);
            let p = edge.curve.point_at(0.5 * (edge.t_start + edge.t_end));
            if let (Some(a), Some(b)) = (body.face_normal_near(f, &p), body.face_normal_near(g, &p))
                && a.dot(&b) > 1.0 - 1e-9
            {
                return Err(KernelError::InvalidInput(
                    "an open face meets a neighbouring face tangentially (a fillet); remove the tangent faces too, or keep the face".into(),
                ));
            }
        }
    }
    // Every face but the open ones moves by the thickness: inward for a positive one.
    let mut new = HashMap::new();
    for (f, face) in body.faces() {
        if open.contains(&f) {
            continue;
        }
        let s = body
            .face_surface(f)
            .ok_or_else(|| KernelError::InvalidInput(format!("{f:?} has no surface")))?;
        let along_outward = -thickness;
        let d = if face.same_sense {
            along_outward
        } else {
            -along_outward
        };
        let moved = offset_surface(&s, d).ok_or_else(|| KernelError::Failed {
            op: "shell",
            stage: "offset",
            reason: "the thickness is larger than a curved face's radius".into(),
            at: None,
        })?;
        new.insert(f, moved);
    }
    let (skin, skin_origins) = replace_surfaces("shell", body, &new, tol).map_err(|e| match e {
        KernelError::InvalidResult(_) => KernelError::Failed {
            op: "shell",
            stage: "offset",
            reason: "the offset faces intersect each other; try a smaller thickness".into(),
            at: None,
        },
        e => e,
    })?;
    if open.is_empty() {
        // Nothing to cut through: the skin is a void inside the body (or the body a void
        // inside the grown skin).
        let (outer, inner, inner_op) = if thickness > 0.0 {
            (body, &skin, 1)
        } else {
            (&skin, body, 0)
        };
        let mut rb = Rebuild::new("shell", tol.linear);
        let tag = |operand: u16| {
            move |f: FaceId| {
                vec![InputRef {
                    operand,
                    entity: EntityRef::Face(f),
                }]
            }
        };
        rb.add_solid(outer, false, &tag(1 - inner_op))?;
        rb.add_solid(inner, true, &tag(inner_op))?;
        let (solid, origins) = rb.finish(tol)?;
        let mut h = ShapeHistory::default();
        for (f, from) in &origins {
            for i in from {
                let EntityRef::Face(src) = i.entity else {
                    continue;
                };
                let is_skin = (i.operand == 1) == (thickness > 0.0);
                if is_skin {
                    if let Some(b) = skin_origins.get(&src).and_then(|v| v.first()) {
                        h.generated.push((Origin::Input(*b), EntityRef::Face(*f)));
                    }
                } else {
                    h.modified.push((
                        InputRef {
                            operand: 0,
                            entity: i.entity,
                        },
                        EntityRef::Face(*f),
                    ));
                }
            }
        }
        return Ok(OpOutput {
            solid,
            history: h,
            warnings: Vec::new(),
        });
    }
    let out = if thickness > 0.0 {
        boolean::boolean(BooleanOp::Subtract, body, std::slice::from_ref(&skin), tol)?
    } else {
        boolean::boolean(BooleanOp::Subtract, &skin, std::slice::from_ref(body), tol)?
    };
    // Map the boolean's operands back to the input body: the skin's faces came from the
    // body's faces.
    let (body_op, skin_op) = if thickness > 0.0 { (0, 1) } else { (1, 0) };
    let skin_face = |r: &InputRef| -> Option<InputRef> {
        if r.operand != skin_op {
            return None;
        }
        match r.entity {
            EntityRef::Face(f) => skin_origins.get(&f).and_then(|v| v.first().copied()),
            _ => None,
        }
    };
    let mut h = ShapeHistory::default();
    let to_body = |r: &InputRef| InputRef {
        operand: 0,
        entity: r.entity,
    };
    for (i, o) in &out.history.modified {
        if i.operand == body_op {
            h.modified.push((to_body(i), *o));
        } else if let Some(src) = skin_face(i) {
            h.generated.push((Origin::Input(src), *o));
        }
    }
    for (g, o) in &out.history.generated {
        match g {
            Origin::Input(i) if i.operand == body_op => {
                h.generated.push((Origin::Input(to_body(i)), *o))
            }
            Origin::Input(i) => {
                if let Some(src) = skin_face(i) {
                    h.generated.push((Origin::Input(src), *o));
                }
            }
            other => h.generated.push((*other, *o)),
        }
    }
    for d in &out.history.deleted {
        if d.operand == body_op {
            h.deleted.push(to_body(d));
        }
    }
    Ok(OpOutput {
        solid: out.solid,
        history: h,
        warnings: out.warnings,
    })
}

/// Tilt `faces` by `spec.angle` about their hinge lines on the neutral plane.
pub(crate) fn draft(
    body: &Solid,
    faces: &[FaceId],
    spec: &DraftSpec,
    tol: &Tolerance,
) -> Result<OpOutput, KernelError> {
    let pull = spec.pull.into_inner();
    let (sin, cos) = spec.angle.sin_cos();
    if spec.angle.is_nan() || spec.angle.abs() >= std::f64::consts::FRAC_PI_2 {
        return Err(KernelError::InvalidInput(
            "draft angle must be less than 90°".into(),
        ));
    }
    let mut new = HashMap::new();
    for &f in faces {
        if !body.faces().any(|(g, _)| g == f) {
            return Err(KernelError::InvalidInput(format!(
                "{f:?} is not a face of the body"
            )));
        }
        let face = body.face(f);
        let s = body
            .face_surface(f)
            .ok_or_else(|| KernelError::InvalidInput(format!("{f:?} has no surface")))?;
        let sense = if face.same_sense { 1.0 } else { -1.0 };
        let drafted = match s {
            FaceSurface::Plane(p) => {
                let n = p.frame.z.into_inner() * sense;
                if parallel(&n, &pull) {
                    return Err(KernelError::InvalidInput(
                        "a face perpendicular to the pull direction cannot be drafted".into(),
                    ));
                }
                let h = n.cross(&pull).normalize();
                // A point on the hinge: on the face's plane and the neutral plane.
                let q = hinge_point(&p.frame.origin, &n, &spec.neutral, &pull, &h);
                let k = h;
                let n2 = n * cos + k.cross(&n) * sin + k * k.dot(&n) * (1.0 - cos);
                FaceSurface::plane(
                    Frame3::new(q, n2 * sense, h)
                        .ok_or_else(|| KernelError::InvalidInput("degenerate draft".into()))?,
                )
            }
            FaceSurface::Cylinder(c) if parallel(&c.frame.z.into_inner(), &pull) => {
                let o = c.frame.origin + pull * pull.dot(&(spec.neutral - c.frame.origin));
                let frame = Frame3::new(o, pull, c.frame.x.into_inner())
                    .ok_or_else(|| KernelError::InvalidInput("degenerate draft".into()))?;
                FaceSurface::Cone(Cone {
                    frame,
                    radius: c.radius,
                    half_angle: -sense * spec.angle,
                })
            }
            _ => {
                return Err(KernelError::Unsupported(
                    "draft of faces other than planes and cylinders along the pull direction",
                ));
            }
        };
        new.insert(f, drafted);
    }
    let (solid, origins) = replace_surfaces("draft", body, &new, tol)?;
    let history = rebuild_history(&solid, &origins, body, tol.linear);
    Ok(OpOutput {
        solid,
        history,
        warnings: Vec::new(),
    })
}

/// A point on the line where the plane through `o` with normal `n` meets the plane
/// through `neutral` with normal `pull`; the line runs along `h`.
fn hinge_point(o: &Point3, n: &Vector3, neutral: &Point3, pull: &Vector3, h: &Vector3) -> Point3 {
    // Solve n·x = n·o, pull·x = pull·neutral, h·x = h·o.
    let m = c360_core_math::Matrix3::from_rows(&[n.transpose(), pull.transpose(), h.transpose()]);
    let rhs = Vector3::new(
        n.dot(&o.coords),
        pull.dot(&neutral.coords),
        h.dot(&o.coords),
    );
    m.try_inverse().map_or(*o, |inv| Point3::from(inv * rhs))
}
