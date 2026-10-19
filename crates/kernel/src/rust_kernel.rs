//! The in-house kernel.

use c360_core_math::{Point3, Similarity3, Tolerance};
use c360_topology::{EntityRef, Solid, ValidityIssue};

use crate::primitives::{self, Built};
use crate::{
    Axis, BodyMesh, BooleanOp, Capabilities, Extent, InputRef, KernelError, MassProperties,
    ModelingKernel, OpOutput, OpResult, Primitive, Profile, ShapeHistory, TessellationParams,
    mass_properties_of_mesh, sweep, tessellate,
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
            ..Capabilities::default()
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

    fn boolean(&self, _: BooleanOp, _: &Solid, _: &[Solid], _: Tolerance) -> OpResult {
        Err(KernelError::Unsupported("boolean"))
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
        // two tessellations at h and h/2 combined as (4·q(h/2) − q(h)) / 3 cancel the
        // leading error term (Richardson extrapolation). Planar solids are exact either
        // way. Sampling is driven by angle alone so that halving it halves every step.
        let at = |degrees: f64| -> Result<MassProperties, KernelError> {
            let params = TessellationParams {
                chord_tolerance: f64::INFINITY,
                angle_tolerance: degrees.to_radians(),
            };
            Ok(mass_properties_of_mesh(&tessellate(body, &params)?))
        };
        let (coarse, fine) = (at(8.0)?, at(4.0)?);
        let x = |c: f64, f: f64| (4.0 * f - c) / 3.0;
        Ok(MassProperties {
            volume: x(coarse.volume, fine.volume),
            area: x(coarse.area, fine.area),
            centroid: Point3::from((fine.centroid.coords * 4.0 - coarse.centroid.coords) / 3.0),
            inertia: (fine.inertia * 4.0 - coarse.inertia) / 3.0,
        })
    }

    fn check(&self, body: &Solid) -> Vec<ValidityIssue> {
        let mut issues = body.check();
        if issues.is_empty() {
            issues = body.check_geometry(&Tolerance::DEFAULT);
        }
        issues
    }
}
