//! Euler operators (Mäntylä, *An Introduction to Solid Modeling*, ch. 9).
//!
//! Each operator changes the counts in the Euler–Poincaré formula
//! `V − E + F − R = 2(S − H)` (R inner loops, S shells, H genus) in a way that keeps it
//! satisfied, so any sequence of them yields a topologically valid shell. They create
//! straight edges and faces without surfaces; callers assign geometry afterwards.
//!
//! | Operator | V | E | F | R | S | H |
//! |---|---|---|---|---|---|---|
//! | [`mvfs`](Solid::mvfs) | +1 | | +1 | | +1 | |
//! | [`mev`](Solid::mev) | +1 | +1 | | | | |
//! | [`mef`](Solid::mef) | | +1 | +1 | | | |
//! | [`kemr`](Solid::kemr) | | −1 | | +1 | | |
//! | [`kfmrh`](Solid::kfmrh) | | | −1 | +1 | | +1 |

use c360_core_math::Point3;

use crate::TopologyError;
use crate::geom::EdgeCurve;
use crate::solid::{
    Coedge, CoedgeId, EdgeId, Face, FaceId, Loop, LoopId, ShellId, Solid, VertexId,
};

/// Entities created by [`Solid::mvfs`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mvfs {
    /// The new lump.
    pub lump: crate::LumpId,
    /// The new shell.
    pub shell: ShellId,
    /// The new face.
    pub face: FaceId,
    /// The face's single (vertex) loop.
    pub loop_id: LoopId,
    /// The new vertex.
    pub vertex: VertexId,
}

impl Solid {
    /// **Make vertex, face, shell**: start a new lump consisting of one vertex and one face
    /// whose only loop is that vertex.
    pub fn mvfs(&mut self, point: Point3) -> Mvfs {
        let lump = self.add_lump();
        let shell = self.add_shell(lump);
        let vertex = self.add_vertex(point);
        let face = self.faces.insert(Face {
            surface: None,
            same_sense: true,
            loops: Vec::new(),
            shell,
            tolerance: c360_core_math::Tolerance::DEFAULT.linear,
        });
        let loop_id = self.loops.insert(Loop {
            face,
            first: None,
            vertex: Some(vertex),
        });
        self.faces[face].loops.push(loop_id);
        self.shells[shell].faces.push(face);
        Mvfs {
            lump,
            shell,
            face,
            loop_id,
            vertex,
        }
    }

    /// The first coedge of loop `l` that ends at `v`.
    fn coedge_ending_at(&self, l: LoopId, v: VertexId) -> Option<CoedgeId> {
        self.loop_coedges(l)
            .into_iter()
            .find(|&c| self.coedge_end(c) == v)
    }

    /// The first coedge of loop `l` that starts at `v`.
    fn coedge_starting_at(&self, l: LoopId, v: VertexId) -> Option<CoedgeId> {
        self.loop_coedges(l)
            .into_iter()
            .find(|&c| self.coedge_start(c) == v)
    }

    fn new_coedge(&mut self, edge: EdgeId, forward: bool, loop_id: LoopId) -> CoedgeId {
        let id = self.coedges.next_id();
        self.coedges.insert(Coedge {
            edge,
            forward,
            loop_id,
            next: id,
            prev: id,
            pcurve: None,
        });
        self.edges[edge].coedges.push(id);
        id
    }

    fn link(&mut self, a: CoedgeId, b: CoedgeId) {
        self.coedges[a].next = b;
        self.coedges[b].prev = a;
    }

    /// **Make edge, vertex**: in loop `l`, add a straight edge from existing vertex `v` to a
    /// new vertex at `point` (a "strut" sticking into the face). If `v` occurs more than
    /// once in the loop the first occurrence is used; see [`mev_at`](Self::mev_at).
    /// Returns the new edge and vertex.
    pub fn mev(
        &mut self,
        l: LoopId,
        v: VertexId,
        point: Point3,
    ) -> Result<(EdgeId, VertexId), TopologyError> {
        let lp = self
            .loops
            .get(l)
            .ok_or(TopologyError::StaleId("mev loop"))?
            .clone();
        match lp.first {
            None if lp.vertex == Some(v) => {
                let (e, v_new, out, back) = self.strut(l, v, point)?;
                self.link(out, back);
                self.link(back, out);
                let lp = &mut self.loops[l];
                lp.first = Some(out);
                lp.vertex = None;
                Ok((e, v_new))
            }
            None => Err(TopologyError::NotInLoop),
            Some(_) => {
                let c_in = self
                    .coedge_ending_at(l, v)
                    .ok_or(TopologyError::NotInLoop)?;
                self.mev_at(c_in, point)
            }
        }
    }

    /// [`mev`](Self::mev) at an explicit position: the strut is inserted right after
    /// coedge `c_in`, from the vertex `c_in` ends at.
    pub fn mev_at(
        &mut self,
        c_in: CoedgeId,
        point: Point3,
    ) -> Result<(EdgeId, VertexId), TopologyError> {
        let co = self
            .coedges
            .get(c_in)
            .ok_or(TopologyError::StaleId("mev coedge"))?;
        let l = co.loop_id;
        let v = self.coedge_end(c_in);
        let after = self.coedges[c_in].next;
        let (e, v_new, out, back) = self.strut(l, v, point)?;
        self.link(c_in, out);
        self.link(out, back);
        self.link(back, after);
        Ok((e, v_new))
    }

    fn strut(
        &mut self,
        l: LoopId,
        v: VertexId,
        point: Point3,
    ) -> Result<(EdgeId, VertexId, CoedgeId, CoedgeId), TopologyError> {
        let v_new = self.add_vertex(point);
        let p = self.vertices[v].point;
        let e = self.add_edge(EdgeCurve::line_between(p, point), 0.0, 1.0, v, v_new)?;
        let out = self.new_coedge(e, true, l);
        let back = self.new_coedge(e, false, l);
        Ok((e, v_new, out, back))
    }

    /// **Make edge, face**: split loop `l` with a straight edge from `v1` to `v2`. The
    /// part of the loop from `v2` back to `v1` stays in `l` (closed by the new edge
    /// `v1 → v2`); the part from `v1` to `v2` becomes the outer loop of a new face in the
    /// same shell. If a vertex occurs more than once in the loop the first occurrence is
    /// used; see [`mef_at`](Self::mef_at). Returns the new edge and face.
    pub fn mef(
        &mut self,
        l: LoopId,
        v1: VertexId,
        v2: VertexId,
    ) -> Result<(EdgeId, FaceId), TopologyError> {
        if !self.loops.contains(l) {
            return Err(TopologyError::StaleId("mef loop"));
        }
        let c1 = self
            .coedge_starting_at(l, v1)
            .ok_or(TopologyError::NotInLoop)?;
        let c2 = self
            .coedge_starting_at(l, v2)
            .ok_or(TopologyError::NotInLoop)?;
        self.mef_at(c1, c2)
    }

    /// [`mef`](Self::mef) between explicit coedges of one loop: the new edge runs from the
    /// start of `c1` to the start of `c2`, and the new face's loop is `c1 … c2.prev` closed
    /// by the new edge.
    pub fn mef_at(
        &mut self,
        c1: CoedgeId,
        c2: CoedgeId,
    ) -> Result<(EdgeId, FaceId), TopologyError> {
        let l = self
            .coedges
            .get(c1)
            .ok_or(TopologyError::StaleId("mef coedge"))?
            .loop_id;
        if self.coedges.get(c2).map(|c| c.loop_id) != Some(l) {
            return Err(TopologyError::NotInLoop);
        }
        let (v1, v2) = (self.coedge_start(c1), self.coedge_start(c2));
        if v1 == v2 {
            return Err(TopologyError::InvalidInput(
                "mef needs two distinct vertices".into(),
            ));
        }
        let (p1, p2) = (self.coedges[c1].prev, self.coedges[c2].prev);
        let face = self.loops[l].face;
        let shell = self.faces[face].shell;

        let new_face = self.faces.insert(Face {
            surface: None,
            same_sense: true,
            loops: Vec::new(),
            shell,
            tolerance: c360_core_math::Tolerance::DEFAULT.linear,
        });
        let new_loop = self.loops.insert(Loop {
            face: new_face,
            first: None,
            vertex: None,
        });
        self.faces[new_face].loops.push(new_loop);
        self.shells[shell].faces.push(new_face);

        let (a, b) = (self.vertices[v1].point, self.vertices[v2].point);
        let e = self.add_edge(EdgeCurve::line_between(a, b), 0.0, 1.0, v1, v2)?;
        let fwd = self.new_coedge(e, true, l);
        let rev = self.new_coedge(e, false, new_loop);

        // Old loop: p1 → fwd → c2 → … ; new loop: p2 → rev → c1 → …
        self.link(p1, fwd);
        self.link(fwd, c2);
        self.link(p2, rev);
        self.link(rev, c1);
        self.loops[l].first = Some(fwd);
        self.loops[new_loop].first = Some(rev);
        let mut c = c1;
        while c != rev {
            self.coedges[c].loop_id = new_loop;
            c = self.coedges[c].next;
        }
        Ok((e, new_face))
    }

    /// **Kill edge, make ring**: remove the edge of coedge `c`, whose two coedges must lie
    /// in the same loop, splitting that loop in two. The part of the loop following `c`
    /// (up to the edge's other coedge) becomes a new inner loop (ring) of the same face,
    /// which is returned; the rest stays in the original loop. A part with no coedges
    /// becomes a vertex loop.
    pub fn kemr(&mut self, c: CoedgeId) -> Result<LoopId, TopologyError> {
        let a = c;
        let edge = self
            .coedges
            .get(a)
            .ok_or(TopologyError::StaleId("kemr coedge"))?
            .edge;
        let b = self.mate(a).ok_or(TopologyError::NonManifold(edge))?;
        let l = self.coedges[a].loop_id;
        if self.coedges[b].loop_id != l {
            return Err(TopologyError::InvalidInput(
                "kemr edge must be used twice by the same loop".into(),
            ));
        }
        let face = self.loops[l].face;
        let (pa, na) = (self.coedges[a].prev, self.coedges[a].next);
        let (pb, nb) = (self.coedges[b].prev, self.coedges[b].next);
        let a_end = self.coedge_end(a);
        let b_end = self.coedge_end(b);

        // Part X: na … pb (the ring, from a's end back to it). Part Y: nb … pa.
        let x_first = if na == b {
            None
        } else {
            self.link(pb, na);
            Some(na)
        };
        let y_first = if nb == a {
            None
        } else {
            self.link(pa, nb);
            Some(nb)
        };

        let ring = self.loops.insert(Loop {
            face,
            first: x_first,
            vertex: if x_first.is_none() { Some(a_end) } else { None },
        });
        {
            let lp = &mut self.loops[l];
            lp.first = y_first;
            lp.vertex = if y_first.is_none() { Some(b_end) } else { None };
        }
        if let Some(first) = x_first {
            let mut c = first;
            loop {
                self.coedges[c].loop_id = ring;
                c = self.coedges[c].next;
                if c == first {
                    break;
                }
            }
        }
        self.faces[face].loops.push(ring);
        self.coedges.remove(a);
        self.coedges.remove(b);
        self.edges.remove(edge);
        Ok(ring)
    }

    /// **Kill face, make ring and hole**: delete face `kill` and turn its only loop into an
    /// inner loop of `keep`, creating a through-hole (genus +1). Both faces must be in the
    /// same shell.
    pub fn kfmrh(&mut self, keep: FaceId, kill: FaceId) -> Result<LoopId, TopologyError> {
        if keep == kill {
            return Err(TopologyError::InvalidInput("kfmrh needs two faces".into()));
        }
        let kf = self
            .faces
            .get(kill)
            .ok_or(TopologyError::StaleId("kfmrh face"))?;
        let keep_shell = self
            .faces
            .get(keep)
            .ok_or(TopologyError::StaleId("kfmrh face"))?
            .shell;
        if kf.shell != keep_shell {
            return Err(TopologyError::InvalidInput(
                "kfmrh faces must share a shell".into(),
            ));
        }
        let [ring] = kf.loops.as_slice() else {
            return Err(TopologyError::InvalidInput(
                "kfmrh face to kill must have exactly one loop".into(),
            ));
        };
        let ring = *ring;
        self.loops[ring].face = keep;
        self.faces[keep].loops.push(ring);
        self.shells[keep_shell].faces.retain(|&f| f != kill);
        self.faces.remove(kill);
        Ok(ring)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arena::Id;
    use crate::check::EulerCounts;

    /// Build a unit cube with Euler operators (Mäntylä's `block` construction).
    pub(crate) fn euler_cube(s: &mut Solid, size: f64) -> (crate::LumpId, FaceId, FaceId) {
        let p = |x: f64, y: f64, z: f64| Point3::new(x * size, y * size, z * size);
        let m = s.mvfs(p(0.0, 0.0, 0.0));
        let l = m.loop_id;
        let v0 = m.vertex;
        let (_, v1) = s.mev(l, v0, p(1.0, 0.0, 0.0)).unwrap();
        let (_, v2) = s.mev(l, v1, p(1.0, 1.0, 0.0)).unwrap();
        let (_, v3) = s.mev(l, v2, p(0.0, 1.0, 0.0)).unwrap();
        // Close the square. The original face keeps v0 v1 v2 v3 (counter-clockwise about
        // +z) and becomes the top once lifted; the new face is the bottom.
        let (_, bottom) = s.mef(l, v3, v0).unwrap();
        let top = m.face;
        let mut tops = Vec::new();
        for (v, (x, y)) in [
            (v0, (0.0, 0.0)),
            (v1, (1.0, 0.0)),
            (v2, (1.0, 1.0)),
            (v3, (0.0, 1.0)),
        ] {
            let (_, t) = s.mev(l, v, p(x, y, 1.0)).unwrap();
            tops.push(t);
        }
        for i in 0..4 {
            s.mef(l, tops[i], tops[(i + 1) % 4]).unwrap();
        }
        (m.lump, bottom, top)
    }

    #[test]
    fn mvfs_counts() {
        let mut s = Solid::new();
        s.mvfs(Point3::origin());
        let c = EulerCounts::of(&s);
        assert_eq!((c.vertices, c.edges, c.faces, c.shells), (1, 0, 1, 1));
        assert!(c.is_consistent());
    }

    #[test]
    fn euler_cube_is_valid_closed_box() {
        let mut s = Solid::new();
        euler_cube(&mut s, 1.0);
        let c = EulerCounts::of(&s);
        assert_eq!((c.vertices, c.edges, c.faces), (8, 12, 6));
        assert_eq!(c.genus(), 0);
        assert!(s.check().is_empty(), "{:?}", s.check());
        // Every face is a quad.
        for (f, _) in s.faces() {
            assert_eq!(s.loop_coedges(s.face(f).loops[0]).len(), 4);
        }
    }

    #[test]
    fn kemr_then_kfmrh_makes_a_through_hole() {
        // A square frame: outer square on the bottom face, inner square connected by a
        // bridge edge which kemr removes, then an inner prism whose far face is merged into
        // the top face with kfmrh.
        let mut s = Solid::new();
        let (_, bottom, top) = euler_cube(&mut s, 3.0);
        let before = EulerCounts::of(&s);

        // Bridge from a top-face vertex into the face, then a square ring.
        let top_loop = s.face(top).loops[0];
        let corner = s.loop_vertices(top_loop)[0];
        let z = s.vertex(corner).point.z;
        let (_, a) = s.mev(top_loop, corner, Point3::new(1.0, 1.0, z)).unwrap();
        let (_, b) = s.mev(top_loop, a, Point3::new(2.0, 1.0, z)).unwrap();
        let (_, c) = s.mev(top_loop, b, Point3::new(2.0, 2.0, z)).unwrap();
        let (_, d) = s.mev(top_loop, c, Point3::new(1.0, 2.0, z)).unwrap();
        let find = |s: &Solid, from: VertexId, to: VertexId| {
            s.loop_coedges(top_loop)
                .into_iter()
                .find(|&k| s.coedge_start(k) == from && s.coedge_end(k) == to)
                .unwrap()
        };
        let (ab, dc) = (find(&s, a, b), find(&s, d, c));
        let (_, hole_face) = s.mef_at(ab, dc).unwrap();
        let bridge_in = find(&s, corner, a);
        let ring = s.kemr(bridge_in).unwrap();
        assert_eq!(s.face(top).loops.len(), 2);
        assert_eq!(s.loop_vertices(ring), vec![a, d, c, b]);
        let c1 = EulerCounts::of(&s);
        assert!(c1.is_consistent(), "{c1:?}");

        // Push the hole face down through the solid with struts and side faces.
        let hole_loop = s.face(hole_face).loops[0];
        let ring_vs = s.loop_vertices(hole_loop);
        let mut low = Vec::new();
        for v in &ring_vs {
            let p = s.vertex(*v).point;
            let (_, w) = s.mev(hole_loop, *v, Point3::new(p.x, p.y, 0.0)).unwrap();
            low.push(w);
        }
        let n = low.len();
        for i in 0..n {
            s.mef(hole_loop, low[i], low[(i + 1) % n]).unwrap();
        }
        // The hole face now sits on the bottom plane; merge it into the bottom face.
        s.kfmrh(bottom, hole_face).unwrap();
        let after = EulerCounts::of(&s);
        assert!(after.is_consistent(), "{after:?}");
        assert_eq!(before.genus(), 0);
        assert_eq!(after.genus(), 1);
        assert!(s.check().is_empty(), "{:?}", s.check());
    }

    #[test]
    fn operators_reject_bad_input() {
        let mut s = Solid::new();
        let m = s.mvfs(Point3::origin());
        assert!(s.mef(m.loop_id, m.vertex, m.vertex).is_err());
        assert!(
            s.mev(Id::new(u32::MAX), m.vertex, Point3::origin())
                .is_err()
        );
        assert!(s.kfmrh(m.face, m.face).is_err());
    }
}
