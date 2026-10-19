//! Render: the wgpu viewport and the conversion of model geometry into GPU meshes.
//!
//! This crate owns every wgpu pipeline that draws model content (shaded faces, edges,
//! sketches, grid, selection highlights). It is UI-toolkit agnostic: it records draw calls
//! into a `wgpu::RenderPass` handed to it, and `ui` decides where that pass comes from.
//!
//! # API direction
//!
//! - [`ViewportRenderer`] holds GPU pipelines and per-frame state; it is created once per
//!   device and drawn every frame.
//! - [`Mesh`] is the GPU-facing triangle format (glam `f32`). It is built from the `f64`
//!   meshes that `kernel` tessellates (render never tessellates B-rep itself, so `io` can
//!   export the same meshes); this is the only place `f64 → f32` conversion happens (see
//!   `docs/adr/0002`).
//! - Picking (screen position → face/edge/vertex) is answered here from GPU id buffers.

use glam::Vec3;

/// A triangle mesh ready for upload to the GPU.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    /// Vertex positions in model space.
    pub positions: Vec<Vec3>,
    /// Per-vertex unit normals, same length as `positions`.
    pub normals: Vec<Vec3>,
    /// Triangle list indices into `positions`.
    pub indices: Vec<u32>,
}

impl Mesh {
    /// Number of triangles.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

/// Draws the 3D viewport into a render pass owned by the caller.
#[derive(Debug)]
pub struct ViewportRenderer {
    background: wgpu::RenderPipeline,
}

impl ViewportRenderer {
    /// Create pipelines for a render target of `target_format` with `sample_count` MSAA
    /// samples and no depth attachment.
    pub fn new(
        device: &wgpu::Device,
        target_format: wgpu::TextureFormat,
        sample_count: u32,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("c360 viewport shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("viewport.wgsl").into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("c360 viewport layout"),
            bind_group_layouts: &[],
            immediate_size: 0,
        });
        let background = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("c360 viewport background"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: sample_count,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(target_format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { background }
    }

    /// Record the viewport's draw calls. The caller sets the viewport/scissor rectangle.
    pub fn paint(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.background);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_mesh_has_no_triangles() {
        assert_eq!(Mesh::default().triangle_count(), 0);
    }

    #[test]
    fn viewport_shader_parses() {
        // Validate the WGSL at test time without needing a GPU.
        let module = naga::front::wgsl::parse_str(include_str!("viewport.wgsl")).unwrap();
        naga::valid::Validator::new(Default::default(), Default::default())
            .validate(&module)
            .unwrap();
    }
}
