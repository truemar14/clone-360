//! Validity checks: referential integrity, manifoldness, closed shells, orientation and
//! geometric consistency.

use c360_core_math::Tolerance;

use crate::geom::SamplingTolerance;
use crate::sample::signed_area2;
use crate::solid::{CoedgeId, EdgeId, FaceId, LoopId, ShellId, Solid, VertexId};

/// Something wrong with a solid's topology or geometry.
#[derive(Debug, Clone, PartialEq)]
pub enum ValidityIssue {
    /// An entity refers to an id that is not live, or two entities disagree about their
    /// relationship (a loop's face does not list the loop, and so on).
    BrokenReference(String),
    /// A loop's coedges do not form a connected cycle.
    BrokenLoop {
        /// The loop.
        loop_id: LoopId,
        /// What is wrong.
        reason: &'static str,
    },
    /// An edge is not used by exactly two coedges, so its shell is open or non-manifold.
    EdgeUseCount {
        /// The edge.
        edge: EdgeId,
        /// How many coedges use it.
        uses: usize,
    },
    /// Both coedges of an edge run in the same direction, so the adjacent faces have
    /// inconsistent orientation.
    InconsistentOrientation {
        /// The edge.
        edge: EdgeId,
    },
    /// An edge's two coedges lie in different shells.
    EdgeSpansShells {
        /// The edge.
        edge: EdgeId,
    },
    /// The faces around a vertex do not form a single disc (e.g. two cones touching at
    /// their tips).
    NonManifoldVertex {
        /// The vertex.
        vertex: VertexId,
    },
    /// A vertex is farther from its edge's curve end than the tolerance.
    VertexOffEdge {
        /// The edge.
        edge: EdgeId,
        /// The vertex.
        vertex: VertexId,
        /// The distance.
        distance: f64,
    },
    /// An edge is farther from one of its faces' surfaces than the tolerance.
    EdgeOffSurface {
        /// The edge.
        edge: EdgeId,
        /// The face.
        face: FaceId,
        /// The largest sampled distance.
        distance: f64,
    },
    /// A coedge on a non-planar analytic face has no p-curve.
    MissingPCurve {
        /// The coedge.
        coedge: CoedgeId,
    },
    /// A coedge's p-curve does not map onto its edge.
    PCurveMismatch {
        /// The coedge.
        coedge: CoedgeId,
        /// The largest sampled distance.
        distance: f64,
    },
    /// A loop winds the wrong way around its face's outward normal (outer loops must be
    /// counter-clockwise, inner loops clockwise).
    WrongLoopWinding {
        /// The face.
        face: FaceId,
        /// The loop.
        loop_id: LoopId,
    },
    /// The Euler–Poincaré formula does not hold for a shell.
    EulerPoincare {
        /// The shell.
        shell: ShellId,
        /// `V − E + F − R`, which must be even and at most 2.
        characteristic: i64,
    },
}

/// Entity counts and the Euler–Poincaré formula `V − E + F − R = 2(S − H)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EulerCounts {
    /// Vertices.
    pub vertices: usize,
    /// Edges.
    pub edges: usize,
    /// Faces.
    pub faces: usize,
    /// Loops, including vertex loops.
    pub loops: usize,
    /// Shells.
    pub shells: usize,
}

impl EulerCounts {
    /// Counts for a whole solid.
    pub fn of(solid: &Solid) -> Self {
        Self {
            vertices: solid.vertex_count(),
            edges: solid.edge_count(),
            faces: solid.face_count(),
            loops: solid.loop_count(),
            shells: solid.shell_count(),
        }
    }

    /// Counts for one shell.
    pub fn of_shell(solid: &Solid, shell: ShellId) -> Self {
        let mut vertices = Vec::new();
        let mut edges = Vec::new();
        let mut loops = 0;
        let faces = &solid.shell(shell).faces;
        for &f in faces {
            edges.extend(solid.face_edges(f));
            for &l in &solid.face(f).loops {
                loops += 1;
                vertices.extend(solid.loop_vertices(l));
            }
        }
        vertices.sort();
        vertices.dedup();
        edges.sort();
        edges.dedup();
        Self {
            vertices: vertices.len(),
            edges: edges.len(),
            faces: faces.len(),
            loops,
            shells: 1,
        }
    }

    /// Inner loops (rings): loops beyond each face's outer loop.
    pub fn rings(&self) -> usize {
        self.loops.saturating_sub(self.faces)
    }

    /// `V − E + F − R`.
    pub fn characteristic(&self) -> i64 {
        self.vertices as i64 - self.edges as i64 + self.faces as i64 - self.rings() as i64
    }

    /// Total genus `H` (number of through-holes), from `V − E + F − R = 2(S − H)`.
    pub fn genus(&self) -> i64 {
        self.shells as i64 - self.characteristic() / 2
    }

    /// Whether the counts can come from a valid set of closed orientable shells.
    pub fn is_consistent(&self) -> bool {
        self.characteristic() % 2 == 0 && self.genus() >= 0
    }
}

impl Solid {
    /// Topological validity: references, loop cycles, two-manifold edges with opposite
    /// uses (closed, consistently oriented shells), manifold vertices and the
    /// Euler–Poincaré formula per shell. Returns every issue found; empty means valid.
    pub fn check(&self) -> Vec<ValidityIssue> {
        let mut issues = Vec::new();
        let broken = |issues: &mut Vec<ValidityIssue>, s: String| {
            issues.push(ValidityIssue::BrokenReference(s));
        };

        for (lump_id, lump) in self.lumps() {
            for &s in &lump.shells {
                match self.shells.get(s) {
                    Some(shell) if shell.lump == lump_id => {}
                    _ => broken(&mut issues, format!("{lump_id:?} lists {s:?}")),
                }
            }
        }
        for (shell_id, shell) in self.shells() {
            if !self
                .lumps
                .get(shell.lump)
                .is_some_and(|l| l.shells.contains(&shell_id))
            {
                broken(&mut issues, format!("{shell_id:?} not listed by its lump"));
            }
            for &f in &shell.faces {
                if self.faces.get(f).map(|f| f.shell) != Some(shell_id) {
                    broken(&mut issues, format!("{shell_id:?} lists {f:?}"));
                }
            }
        }
        for (face_id, face) in self.faces() {
            if !self
                .shells
                .get(face.shell)
                .is_some_and(|s| s.faces.contains(&face_id))
            {
                broken(&mut issues, format!("{face_id:?} not listed by its shell"));
            }
            if face.loops.is_empty() {
                broken(&mut issues, format!("{face_id:?} has no loops"));
            }
            for &l in &face.loops {
                if self.loops.get(l).map(|l| l.face) != Some(face_id) {
                    broken(&mut issues, format!("{face_id:?} lists {l:?}"));
                }
            }
        }
        for (loop_id, lp) in self.loops() {
            if !self
                .faces
                .get(lp.face)
                .is_some_and(|f| f.loops.contains(&loop_id))
            {
                broken(&mut issues, format!("{loop_id:?} not listed by its face"));
            }
            self.check_loop_cycle(loop_id, &mut issues);
        }
        for (cid, co) in self.coedges() {
            if !self
                .edges
                .get(co.edge)
                .is_some_and(|e| e.coedges.contains(&cid))
            {
                broken(&mut issues, format!("{cid:?} not listed by its edge"));
            }
            if !self.loops.contains(co.loop_id) {
                broken(&mut issues, format!("{cid:?} has stale loop"));
            }
        }
        if !issues.is_empty() {
            // Navigation below assumes intact references.
            return issues;
        }

        for (eid, edge) in self.edges() {
            if edge.coedges.len() != 2 {
                issues.push(ValidityIssue::EdgeUseCount {
                    edge: eid,
                    uses: edge.coedges.len(),
                });
                continue;
            }
            let (a, b) = (self.coedge(edge.coedges[0]), self.coedge(edge.coedges[1]));
            if a.forward == b.forward {
                issues.push(ValidityIssue::InconsistentOrientation { edge: eid });
            }
            let shell_of = |c: CoedgeId| self.face(self.coedge_face(c)).shell;
            if shell_of(edge.coedges[0]) != shell_of(edge.coedges[1]) {
                issues.push(ValidityIssue::EdgeSpansShells { edge: eid });
            }
        }
        if issues.is_empty() {
            self.check_vertex_discs(&mut issues);
            for (shell_id, _) in self.shells() {
                let counts = EulerCounts::of_shell(self, shell_id);
                if !counts.is_consistent() || counts.characteristic() > 2 {
                    issues.push(ValidityIssue::EulerPoincare {
                        shell: shell_id,
                        characteristic: counts.characteristic(),
                    });
                }
            }
        }
        issues
    }

    fn check_loop_cycle(&self, l: LoopId, issues: &mut Vec<ValidityIssue>) {
        let lp = self.loop_(l);
        let Some(first) = lp.first else {
            if !lp.vertex.is_some_and(|v| self.vertices.contains(v)) {
                issues.push(ValidityIssue::BrokenLoop {
                    loop_id: l,
                    reason: "vertex loop without a live vertex",
                });
            }
            return;
        };
        let mut c = first;
        for _ in 0..=self.coedges.len() {
            let Some(co) = self.coedges.get(c) else {
                issues.push(ValidityIssue::BrokenLoop {
                    loop_id: l,
                    reason: "stale coedge",
                });
                return;
            };
            if co.loop_id != l {
                issues.push(ValidityIssue::BrokenLoop {
                    loop_id: l,
                    reason: "coedge belongs to another loop",
                });
                return;
            }
            if !self.edges.contains(co.edge) || !self.coedges.contains(co.next) {
                issues.push(ValidityIssue::BrokenLoop {
                    loop_id: l,
                    reason: "stale edge or next coedge",
                });
                return;
            }
            if self.coedge(co.next).prev != c {
                issues.push(ValidityIssue::BrokenLoop {
                    loop_id: l,
                    reason: "next/prev links disagree",
                });
                return;
            }
            if self.coedge_end(c) != self.coedge_start(co.next) {
                issues.push(ValidityIssue::BrokenLoop {
                    loop_id: l,
                    reason: "consecutive coedges do not share a vertex",
                });
                return;
            }
            c = co.next;
            if c == first {
                return;
            }
        }
        issues.push(ValidityIssue::BrokenLoop {
            loop_id: l,
            reason: "cycle does not close",
        });
    }

    /// Around each vertex the coedges leaving it must form one cycle under
    /// `c → mate(prev(c))`: the incident faces form a single disc.
    fn check_vertex_discs(&self, issues: &mut Vec<ValidityIssue>) {
        let mut outgoing: std::collections::HashMap<VertexId, Vec<CoedgeId>> =
            std::collections::HashMap::new();
        for (c, _) in self.coedges() {
            outgoing.entry(self.coedge_start(c)).or_default().push(c);
        }
        for (v, outs) in outgoing {
            let first = outs[0];
            let mut c = first;
            let mut count = 0;
            loop {
                count += 1;
                let Some(m) = self.mate(self.coedge(c).prev) else {
                    break;
                };
                c = m;
                if c == first || count > outs.len() {
                    break;
                }
            }
            if count != outs.len() {
                issues.push(ValidityIssue::NonManifoldVertex { vertex: v });
            }
        }
    }

    /// Geometric validity: vertices on their edges' curves, edges on their faces'
    /// surfaces, p-curves consistent with edges, and loops winding correctly about each
    /// face's outward normal. Distances are compared against the larger of `tol.linear`
    /// and the entities' own tolerances.
    pub fn check_geometry(&self, tol: &Tolerance) -> Vec<ValidityIssue> {
        let mut issues = Vec::new();
        let opts = SamplingTolerance::new(f64::INFINITY, 0.3);
        for (eid, edge) in self.edges() {
            for (v, t) in [(edge.start, edge.t_start), (edge.end, edge.t_end)] {
                let vt = self.vertex(v);
                let d = (edge.curve.point_at(t) - vt.point).norm();
                if d > tol.linear.max(vt.tolerance).max(edge.tolerance) {
                    issues.push(ValidityIssue::VertexOffEdge {
                        edge: eid,
                        vertex: v,
                        distance: d,
                    });
                }
            }
        }
        for (fid, face) in self.faces() {
            let Some(surface) = self.face_surface(fid) else {
                continue;
            };
            for &l in &face.loops {
                for c in self.loop_coedges(l) {
                    let co = self.coedge(c);
                    let edge = self.edge(co.edge);
                    let limit = tol.linear.max(edge.tolerance).max(face.tolerance);
                    let ts = self.edge_params(co.edge, &opts);
                    let off = ts
                        .iter()
                        .map(|&t| surface.distance_to(&edge.curve.point_at(t)))
                        .fold(0.0, f64::max);
                    if off > limit {
                        issues.push(ValidityIssue::EdgeOffSurface {
                            edge: co.edge,
                            face: fid,
                            distance: off,
                        });
                    }
                    match &co.pcurve {
                        // Off a seam, projection stands in for a missing p-curve
                        // on a NURBS face; on a seam it cannot tell the sides apart.
                        None if !surface.is_planar()
                            && (surface.is_analytic() || self.is_seam(c)) =>
                        {
                            issues.push(ValidityIssue::MissingPCurve { coedge: c });
                        }
                        None => {}
                        Some(pc) => {
                            let mismatch = ts
                                .iter()
                                .map(|&t| {
                                    (surface.point_at(pc.uv_at(t)) - edge.curve.point_at(t)).norm()
                                })
                                .fold(0.0, f64::max);
                            if mismatch > limit {
                                issues.push(ValidityIssue::PCurveMismatch {
                                    coedge: c,
                                    distance: mismatch,
                                });
                            }
                        }
                    }
                }
                if let Ok(boundary) = self.loop_boundary(l, &surface, &opts) {
                    if boundary.len() < 2 {
                        continue;
                    }
                    let uv: Vec<_> = boundary.iter().map(|b| b.uv).collect();
                    let area = signed_area2(&uv);
                    let outer = face.loops.first() == Some(&l);
                    if (area > 0.0) != (outer == face.same_sense) {
                        issues.push(ValidityIssue::WrongLoopWinding {
                            face: fid,
                            loop_id: l,
                        });
                    }
                }
            }
        }
        issues
    }
}
