//! Render: the 3D viewport.
//!
//! This crate draws model content (shaded bodies, B-rep edges, sketch curves, the ground
//! grid, selection highlights and the ViewCube) with wgpu, and answers picking queries. It
//! is UI-toolkit agnostic: it records its 3D pass into its own offscreen targets and
//! composites the result into a `wgpu::RenderPass` handed to it, and `ui` decides where
//! that pass comes from (an egui paint callback in the app, an offscreen texture in tests).
//!
//! # Pieces
//!
//! - [`MeshData`] is the input format: `f64` triangles with per-triangle face ids plus
//!   B-rep edges and vertices, as tessellated by `kernel`. Render never tessellates B-rep
//!   itself. Meshes are converted to `f32` relative to their own centre when added to the
//!   [`Scene`] (see `docs/adr/0002`).
//! - [`Scene`] holds meshes, placed instances of them, free curve sets and the current
//!   [`Selection`].
//! - [`Camera`] and [`NavigationController`] implement Fusion-style navigation: orbit, pan,
//!   zoom to cursor, perspective/orthographic, fit, standard views, animated transitions.
//! - [`ViewportRenderer`] mirrors the scene on the GPU and draws it with one uber-shader
//!   (`viewport.wgsl`): 4× MSAA, three-light matte shading, anti-aliased thick edges,
//!   silhouettes from the depth buffer, an adaptive grid, transparency and highlights.
//! - [`pick`] finds the face, edge, vertex or curve under the cursor on the CPU (BVH ray
//!   cast for faces, pixel distance for the rest).
//! - The ViewCube ([`view_cube_hit`], [`CubeRegion`]) turns the camera to 26 directions.
//! - [`HeadlessRenderer`] renders to an [`Image`] without a window, for snapshot tests.

mod bvh;
mod camera;
mod gpu;
mod headless;
mod mesh;
mod navigation;
mod picking;
mod scene;
mod viewcube;

pub use camera::{Camera, DepthRange, OrbitMode, Projection, StandardView, UpAxis};
pub use glam;
pub use gpu::{FrameInput, FrameStats, MSAA_SAMPLES, ViewOptions, ViewportRenderer, VisualStyle};
pub use headless::{HEADLESS_FORMAT, HeadlessError, HeadlessRenderer, Image, ImageDiff};
pub use mesh::{EdgePolyline, MeshData, MeshError, VertexMarker};
pub use navigation::{Modifiers, NavAction, NavigationController, PointerButton};
pub use picking::{PickHit, PickOptions, pick};
pub use scene::{
    Aabb, BodyStyle, Curve, CurveSet, CurveSetId, Instance, InstanceId, MeshId, Scene, SceneError,
    SceneItem, SectionPlane, Selection,
};
pub use viewcube::{CubeRegion, VIEW_CUBE_MARGIN, VIEW_CUBE_SIZE, view_cube_hit, view_cube_rect};
pub use wgpu;

#[cfg(test)]
mod tests {
    #[test]
    fn viewport_shader_parses() {
        // Validate the WGSL at test time without needing a GPU.
        let module = naga::front::wgsl::parse_str(include_str!("viewport.wgsl")).unwrap();
        naga::valid::Validator::new(Default::default(), Default::default())
            .validate(&module)
            .unwrap();
    }
}
