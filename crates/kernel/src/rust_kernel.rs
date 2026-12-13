//! The in-house kernel.

use c360_core_math::{Similarity3, Tolerance};
use c360_topology::geom::SamplingTolerance;
use c360_topology::{EdgeId, EntityRef, FaceId, Solid, ValidityIssue};

use crate::boolean;
use crate::mass::{MeshIntegrals, mean_vertex};
use crate::primitives::{self, Built};
use crate::tessellate::tessellate_with;
use crate::{
    Axis, BodyMesh, BooleanOp, Capabilities, ChamferSpec, DraftSpec, Extent, FilletRadius,
    InputRef, KernelError, MassProperties, ModelingKernel, OpOutput, OpResult, Primitive, Profile,
    ShapeHistory, TessellationParams, blend, shell, sweep, tessellate,
};

/// Clone 360's own B-rep kernel (ADR 0001).
#[derive(Debug, Default, Clone, Copy)]
pub struct RustKernel;

impl RustKernel {
    /// Validate a freshly built solid and wrap it with its history.
    fn finish(built: Built, tol: &Tolerance) -> OpResult {
        let mut issues = built.solid.check();
        if issues.is_empty() {
            issues = built.solid.check_geometry(tol);
        }
        if !issues.is_empty() {
            return Err(KernelError::InvalidResult(issues));
        }
        Ok(OpOutput {
            solid: built.solid,
            history: built.history,
            warnings: Vec::new(),
        })
    }
}

impl ModelingKernel for RustKernel {
    fn name(&self) -> &str {
        "clone-360 rust kernel"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            primitives: true,
            extrude: true,
            revolve: true,
            planar_booleans: true,
            curved_booleans: true,
            blends: true,
            shell: true,
            draft: true,
        }
    }

    fn primitive(&self, primitive: &Primitive, tol: Tolerance) -> OpResult {
        Self::finish(primitives::build(primitive, &tol)?, &tol)
    }

    fn extrude(&self, profile: &Profile, extent: &Extent, tol: Tolerance) -> OpResult {
        Self::finish(sweep::extrude(profile, extent, &tol)?, &tol)
    }

    fn revolve(&self, profile: &Profile, axis: &Axis, angle: f64, tol: Tolerance) -> OpResult {
        Self::finish(sweep::revolve(profile, axis, angle, &tol)?, &tol)
    }

    fn mirror(&self, body: &Solid, plane: &c360_core_math::Frame3, tol: Tolerance) -> OpResult {
        Self::finish(crate::mirror::mirror(body, plane)?, &tol)
    }

    fn sweep(
        &self,
        profile: &Profile,
        path: &crate::SweepPath,
        orientation: crate::SweepOrientation,
        tol: Tolerance,
    ) -> OpResult {
        Self::finish(
            crate::sweep_path::sweep(profile, path, orientation, &tol)?,
            &tol,
        )
    }

    fn loft(&self, sections: &[Profile], tol: Tolerance) -> OpResult {
        Self::finish(crate::loft::loft(sections, &tol)?, &tol)
    }

    fn boolean(&self, op: BooleanOp, target: &Solid, tools: &[Solid], tol: Tolerance) -> OpResult {
        let out = boolean::boolean(op, target, tools, &tol)?;
        let warnings = out.warnings;
        let mut done = Self::finish(
            Built {
                solid: out.solid,
                history: out.history,
            },
            &tol,
        )?;
        done.warnings = warnings;
        Ok(done)
    }

    fn fillet(
        &self,
        body: &Solid,
        edges: &[EdgeId],
        radius: &FilletRadius,
        tol: Tolerance,
    ) -> OpResult {
        let FilletRadius::Constant(r) = *radius;
        blend::blend(body, edges, &blend::BlendSpec::Fillet(r), &tol)
    }

    fn chamfer(
        &self,
        body: &Solid,
        edges: &[EdgeId],
        spec: &ChamferSpec,
        tol: Tolerance,
    ) -> OpResult {
        let spec = match *spec {
            ChamferSpec::EqualDistance(d) => blend::BlendSpec::Chamfer(d, d),
            ChamferSpec::TwoDistances(a, b) => blend::BlendSpec::Chamfer(a, b),
            ChamferSpec::DistanceAngle(d, angle) => blend::BlendSpec::ChamferAngle(d, angle),
        };
        blend::blend(body, edges, &spec, &tol)
    }

    fn shell(
        &self,
        body: &Solid,
        open_faces: &[FaceId],
        thickness: f64,
        tol: Tolerance,
    ) -> OpResult {
        let out = shell::shell(body, open_faces, thickness, &tol)?;
        let warnings = out.warnings;
        let mut done = Self::finish(
            Built {
                solid: out.solid,
                history: out.history,
            },
            &tol,
        )?;
        done.warnings = warnings;
        Ok(done)
    }

    fn draft(&self, body: &Solid, faces: &[FaceId], spec: &DraftSpec, tol: Tolerance) -> OpResult {
        shell::draft(body, faces, spec, &tol)
    }

    fn transform(&self, body: &Solid, xf: &Similarity3) -> OpResult {
        let mut solid = body.clone();
        solid
            .transform(xf)
            .map_err(|e| KernelError::InvalidInput(e.to_string()))?;
        let mut history = ShapeHistory::default();
        let same = |entity| (InputRef { operand: 0, entity }, entity);
        history
            .modified
            .extend(solid.faces().map(|(id, _)| same(EntityRef::Face(id))));
        history
            .modified
            .extend(solid.edges().map(|(id, _)| same(EntityRef::Edge(id))));
        history
            .modified
            .extend(solid.vertices().map(|(id, _)| same(EntityRef::Vertex(id))));
        Ok(OpOutput {
            solid,
            history,
            warnings: Vec::new(),
        })
    }

    fn tessellate(
        &self,
        body: &Solid,
        params: &TessellationParams,
    ) -> Result<BodyMesh, KernelError> {
        tessellate(body, params)
    }

    fn mass_properties(
        &self,
        body: &Solid,
        _tol: Tolerance,
    ) -> Result<MassProperties, KernelError> {
        // Polygonal approximation errors shrink with the square of the angular step, so
        // integrals from a tessellation q(h) and one with every segment split in half
        // q(h/2) combine as (4·q(h/2) − q(h)) / 3 to cancel the leading error term
        // (Richardson extrapolation). The halving is exact (`subdivisions = 2`), and the
        // raw integrals are extrapolated before the centroid and inertia are derived from
        // them, since those are not linear in the mesh. Planar solids are exact either way.
        let coarse = SamplingTolerance::new(f64::INFINITY, 6f64.to_radians());
        let fine = SamplingTolerance {
            subdivisions: 2,
            ..coarse
        };
        let coarse = tessellate_with(body, &coarse)?;
        let fine = tessellate_with(body, &fine)?;
        let r = mean_vertex(&fine);
        let q = MeshIntegrals::of(&fine, r).combine(
            4.0 / 3.0,
            &MeshIntegrals::of(&coarse, r),
            -1.0 / 3.0,
        );
        Ok(q.properties(r))
    }

    fn check(&self, body: &Solid) -> Vec<ValidityIssue> {
        let mut issues = body.check();
        if issues.is_empty() {
            issues = body.check_geometry(&Tolerance::DEFAULT);
        }
        issues
    }
}
