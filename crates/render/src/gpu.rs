//! [`ViewportRenderer`]: mirrors a [`Scene`] on the GPU and draws it.
//!
//! A frame has two halves so it fits both egui's paint callbacks and headless rendering:
//!
//! 1. [`ViewportRenderer::prepare`] uploads whatever changed and records the 3D pass into
//!    the renderer's own 4× MSAA colour + depth targets (resolved into a single-sample
//!    texture).
//! 2. [`ViewportRenderer::paint`] composites that image into the caller's render pass,
//!    adding silhouette outlines from the depth buffer and converting to the caller's
//!    format.
//!
//! Draw order inside the 3D pass: background, opaque bodies (one instanced draw per mesh),
//! ground grid, edges and curves, transparent bodies (back to front), selection and hover
//! highlights, then the ViewCube in its corner.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;

use glam::{DMat3, DMat4, DVec3};

use crate::camera::{Camera, Projection};
use crate::scene::{
    CurveGeometry, CurveSetId, GpuSegment, GpuVertex, IdRange, MeshGeometry, MeshId, Scene,
    SceneItem, find_range,
};
use crate::viewcube::{self, CubeRegion, CubeVertex};

/// MSAA sample count of the 3D pass.
pub const MSAA_SAMPLES: u32 = 4;
const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// How bodies are drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VisualStyle {
    /// Shaded faces only.
    Shaded,
    /// Shaded faces with dark B-rep edges (Fusion's default).
    #[default]
    ShadedWithEdges,
    /// Edges only.
    Wireframe,
}

/// Global display settings for the viewport.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewOptions {
    /// How bodies are drawn.
    pub visual_style: VisualStyle,
    /// Draw the ground grid.
    pub show_grid: bool,
    /// Draw the ViewCube.
    pub show_view_cube: bool,
    /// Outline silhouettes found in the depth buffer.
    pub silhouettes: bool,
    /// The ViewCube region under the cursor, highlighted.
    pub view_cube_hover: Option<CubeRegion>,
    /// Colour of B-rep edges and silhouettes (sRGB).
    pub edge_color: [f32; 3],
    /// Selection highlight (sRGB).
    pub selection_color: [f32; 3],
    /// Hover highlight (sRGB).
    pub hover_color: [f32; 3],
    /// Background gradient top and bottom (sRGB).
    pub background: [[f32; 3]; 2],
}

impl Default for ViewOptions {
    fn default() -> Self {
        Self {
            visual_style: VisualStyle::ShadedWithEdges,
            show_grid: true,
            show_view_cube: true,
            silhouettes: true,
            view_cube_hover: None,
            edge_color: [0.08, 0.08, 0.09],
            selection_color: [0.02, 0.45, 0.85],
            hover_color: [0.45, 0.78, 1.0],
            background: [[0.96, 0.97, 0.98], [0.74, 0.78, 0.83]],
        }
    }
}

/// Everything one frame needs.
#[derive(Debug, Clone, Copy)]
pub struct FrameInput<'a> {
    /// What to draw.
    pub scene: &'a Scene,
    /// From where.
    pub camera: &'a Camera,
    /// How.
    pub options: &'a ViewOptions,
    /// Target size in physical pixels.
    pub size: [u32; 2],
    /// Physical pixels per logical point (line widths and the ViewCube are in points).
    pub pixels_per_point: f32,
}

/// Counters for the last prepared frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FrameStats {
    /// Triangles submitted.
    pub triangles: u64,
    /// Line segments submitted.
    pub segments: u64,
    /// Draw calls recorded.
    pub draw_calls: u32,
    /// Bytes of geometry uploaded this frame.
    pub uploaded_bytes: u64,
}

/// sRGB → linear for one channel.
pub(crate) fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear(c: [f32; 3]) -> [f32; 3] {
    c.map(srgb_to_linear)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn rgba(c: [f32; 3], a: f32) -> [f32; 4] {
    [c[0], c[1], c[2], a]
}

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct FrameUniform {
    proj: [[f32; 4]; 4],
    inv_proj: [[f32; 4]; 4],
    viewport: [f32; 4],
    key_light: [f32; 4],
    fill_light: [f32; 4],
    rim_light: [f32; 4],
    sky: [f32; 4],
    ground: [f32; 4],
    bg_top: [f32; 4],
    bg_bottom: [f32; 4],
    grid_origin: [f32; 4],
    grid_u: [f32; 4],
    grid_v: [f32; 4],
    grid_normal: [f32; 4],
    grid_minor: [f32; 4],
    grid_major: [f32; 4],
    silhouette: [f32; 4],
    depth: [f32; 4],
    section: [f32; 4],
    section_cap: [f32; 4],
}

/// Per-draw uniforms for lines and the ViewCube, padded to the dynamic-offset alignment.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BodyUniform {
    model_view: [[f32; 4]; 4],
    color: [f32; 4],
    params: [f32; 4],
    target: [f32; 4],
    _pad: [[f32; 4]; 9],
}
const BODY_STRIDE: u64 = std::mem::size_of::<BodyUniform>() as u64;
const _: () = assert!(BODY_STRIDE == 256);

/// Per-instance vertex data for the mesh pipelines.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct InstanceRaw {
    model_view: [[f32; 4]; 4],
    normal_matrix: [[f32; 4]; 3],
    color: [f32; 4],
    flags: [u32; 4],
}

/// Colour of the cut faces of a section view.
const SECTION_CAP: [f32; 3] = [0.86, 0.45, 0.33];

const FLAG_SELECTED: u32 = 1;
const FLAG_HOVERED: u32 = 2;
const FLAG_HIGHLIGHT: u32 = 4;
const FLAG_MIRRORED: u32 = 8;
/// The instance is not cut by the section plane.
const FLAG_UNCUT: u32 = 16;

#[derive(Debug)]
struct GpuMesh {
    source: Arc<MeshGeometry>,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    edges: Option<wgpu::Buffer>,
}

#[derive(Debug)]
struct GpuCurves {
    source: Arc<CurveGeometry>,
    segments: Option<wgpu::Buffer>,
}

#[derive(Debug)]
struct Targets {
    size: [u32; 2],
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    resolved: wgpu::TextureView,
    composite: wgpu::BindGroup,
}

/// A buffer that grows to fit what is written to it.
#[derive(Debug)]
struct GrowBuffer {
    buffer: wgpu::Buffer,
    usage: wgpu::BufferUsages,
    label: &'static str,
}

impl GrowBuffer {
    fn new(
        device: &wgpu::Device,
        label: &'static str,
        usage: wgpu::BufferUsages,
        size: u64,
    ) -> Self {
        let usage = usage | wgpu::BufferUsages::COPY_DST;
        Self {
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size.max(256),
                usage,
                mapped_at_creation: false,
            }),
            usage,
            label,
        }
    }

    /// Write `data`, reallocating if needed. Returns whether the buffer was replaced.
    fn write(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &[u8]) -> bool {
        let mut grew = false;
        if data.len() as u64 > self.buffer.size() {
            let size = (data.len() as u64).next_power_of_two();
            *self = Self::new(device, self.label, self.usage, size);
            grew = true;
        }
        if !data.is_empty() {
            queue.write_buffer(&self.buffer, 0, data);
        }
        grew
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MeshPipe {
    Opaque,
    Transparent,
    Highlight,
    /// Highlight over a transparent body, pushed back like the body itself.
    HighlightBehind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineSource {
    Edges(MeshId),
    Curves(CurveSetId),
    Overlay,
}

#[derive(Debug, Clone, PartialEq)]
enum Draw {
    Background,
    Mesh {
        pipe: MeshPipe,
        mesh: MeshId,
        indices: Range<u32>,
        instances: Range<u32>,
    },
    Grid,
    Lines {
        slot: u32,
        source: LineSource,
        segments: Range<u32>,
    },
    /// Switch to the ViewCube's corner viewport and draw its faces.
    CubeFaces {
        slot: u32,
        rect: [f32; 4],
        vertices: u32,
    },
}

/// Draws the 3D viewport. See the [module docs](self).
#[derive(Debug)]
pub struct ViewportRenderer {
    output_format: wgpu::TextureFormat,
    frame_buffer: wgpu::Buffer,
    frame_bind_group: wgpu::BindGroup,
    body_layout: wgpu::BindGroupLayout,
    body_buffer: GrowBuffer,
    body_bind_group: wgpu::BindGroup,
    composite_layout: wgpu::BindGroupLayout,
    silhouettes_supported: bool,
    background: wgpu::RenderPipeline,
    mesh_opaque: wgpu::RenderPipeline,
    mesh_transparent: wgpu::RenderPipeline,
    mesh_highlight: wgpu::RenderPipeline,
    mesh_highlight_behind: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    grid: wgpu::RenderPipeline,
    cube: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    instance_buffer: GrowBuffer,
    overlay_buffer: GrowBuffer,
    cube_buffer: GrowBuffer,
    meshes: HashMap<MeshId, GpuMesh>,
    curves: HashMap<CurveSetId, GpuCurves>,
    targets: Option<Targets>,
    draws: Vec<Draw>,
    stats: FrameStats,
}

fn mat(m: DMat4) -> [[f32; 4]; 4] {
    m.as_mat4().to_cols_array_2d()
}

impl ViewportRenderer {
    /// Create the renderer for an output of `output_format` with `output_samples` MSAA
    /// samples and no depth attachment (the format and sample count of the render pass
    /// given to [`ViewportRenderer::paint`]).
    pub fn new(
        device: &wgpu::Device,
        output_format: wgpu::TextureFormat,
        output_samples: u32,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("c360 viewport shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("viewport.wgsl").into()),
        });
        let vis = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
        let uniform_entry = |binding, dynamic| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: vis,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: dynamic,
                min_binding_size: None,
            },
            count: None,
        };
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("c360 frame layout"),
            entries: &[uniform_entry(0, false)],
        });
        let body_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("c360 body layout"),
            entries: &[uniform_entry(0, true)],
        });
        // OpenGL cannot read depth textures in shaders (naga's GLSL backend rejects it), so
        // there the composite step runs without silhouettes.
        let silhouettes_supported = device.adapter_info().backend != wgpu::Backend::Gl;
        let mut composite_entries = vec![
            uniform_entry(0, false),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ];
        if silhouettes_supported {
            composite_entries.push(wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: true,
                },
                count: None,
            });
        }
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("c360 composite layout"),
            entries: &composite_entries,
        });
        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("c360 frame uniforms"),
            size: std::mem::size_of::<FrameUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("c360 frame bind group"),
            layout: &frame_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: frame_buffer.as_entire_binding(),
            }],
        });
        let body_buffer = GrowBuffer::new(
            device,
            "c360 body uniforms",
            wgpu::BufferUsages::UNIFORM,
            64 * BODY_STRIDE,
        );
        let body_bind_group = Self::body_bind_group(device, &body_layout, &body_buffer.buffer);

        let main_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("c360 main layout"),
            bind_group_layouts: &[Some(&frame_layout), Some(&body_layout)],
            immediate_size: 0,
        });
        let composite_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("c360 composite layout"),
                bind_group_layouts: &[Some(&composite_layout)],
                immediate_size: 0,
            });

        let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
        let depth = |write: bool, compare| {
            Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(write),
                depth_compare: Some(compare),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            })
        };
        let msaa = wgpu::MultisampleState {
            count: MSAA_SAMPLES,
            ..Default::default()
        };
        let pipeline = |label: &str,
                        vs: &str,
                        fs: &str,
                        buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
                        primitive: wgpu::PrimitiveState,
                        depth_stencil: Option<wgpu::DepthStencilState>,
                        blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&main_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                primitive,
                depth_stencil,
                multisample: msaa,
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR_FORMAT,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };

        let triangles = wgpu::PrimitiveState::default();
        let ge = wgpu::CompareFunction::GreaterEqual;
        let background = pipeline(
            "c360 background",
            "vs_fullscreen",
            "fs_background",
            &[],
            triangles,
            depth(false, wgpu::CompareFunction::Always),
            None,
        );
        const MESH_ATTRS: [wgpu::VertexAttribute; 2] =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Snorm16x4];
        const INSTANCE_ATTRS: [wgpu::VertexAttribute; 9] = wgpu::vertex_attr_array![
            2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4,
            6 => Float32x4, 7 => Float32x4, 8 => Float32x4,
            9 => Float32x4, 10 => Uint32x4
        ];
        let mesh_buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<GpuVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &MESH_ATTRS,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<InstanceRaw>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &INSTANCE_ATTRS,
            }),
        ];
        // Bodies are drawn two-sided: open surface bodies and section views show their
        // inside, which the shader lights with a flipped normal.
        let mesh_opaque = pipeline(
            "c360 mesh opaque",
            "vs_mesh",
            "fs_mesh",
            &mesh_buffers,
            triangles,
            depth(true, ge),
            None,
        );
        // Transparent bodies (construction planes, ghosted bodies) are pushed slightly
        // away from the eye, so an opaque face lying in the same plane hides them evenly
        // instead of z-fighting with them in stripes. The depth buffer is reversed, so
        // "away" is a negative bias.
        let behind = || {
            let mut state = depth(false, ge);
            if let Some(state) = state.as_mut() {
                state.bias = wgpu::DepthBiasState {
                    constant: -4,
                    slope_scale: -2.0,
                    clamp: 0.0,
                };
            }
            state
        };
        let mesh_transparent = pipeline(
            "c360 mesh transparent",
            "vs_mesh",
            "fs_mesh",
            &mesh_buffers,
            triangles,
            behind(),
            blend,
        );
        let mesh_highlight = pipeline(
            "c360 mesh highlight",
            "vs_mesh",
            "fs_mesh",
            &mesh_buffers,
            triangles,
            depth(false, ge),
            blend,
        );
        let mesh_highlight_behind = pipeline(
            "c360 mesh highlight behind",
            "vs_mesh",
            "fs_mesh",
            &mesh_buffers,
            triangles,
            behind(),
            blend,
        );
        const LINE_ATTRS: [wgpu::VertexAttribute; 2] =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
        let lines = pipeline(
            "c360 lines",
            "vs_line",
            "fs_line",
            &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<GpuSegment>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &LINE_ATTRS,
            })],
            triangles,
            depth(false, ge),
            blend,
        );
        let grid = pipeline(
            "c360 grid",
            "vs_fullscreen",
            "fs_grid",
            &[],
            triangles,
            depth(false, ge),
            blend,
        );
        const CUBE_ATTRS: [wgpu::VertexAttribute; 3] =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4];
        let cube = pipeline(
            "c360 view cube",
            "vs_cube",
            "fs_cube",
            &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<CubeVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &CUBE_ATTRS,
            })],
            wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..triangles
            },
            depth(false, wgpu::CompareFunction::Always),
            blend,
        );
        let encode = if output_format.is_srgb() { 0.0 } else { 1.0 };
        let composite = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("c360 composite"),
            layout: Some(&composite_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_fullscreen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: triangles,
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: output_samples.max(1),
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(if silhouettes_supported {
                    "fs_composite"
                } else {
                    "fs_composite_flat"
                }),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[("ENCODE_SRGB", encode)],
                    ..Default::default()
                },
                targets: &[Some(output_format.into())],
            }),
            multiview_mask: None,
            cache: None,
        });

        Self {
            output_format,
            frame_buffer,
            frame_bind_group,
            body_layout,
            body_buffer,
            body_bind_group,
            composite_layout,
            silhouettes_supported,
            background,
            mesh_opaque,
            mesh_transparent,
            mesh_highlight,
            mesh_highlight_behind,
            lines,
            grid,
            cube,
            composite,
            instance_buffer: GrowBuffer::new(
                device,
                "c360 instances",
                wgpu::BufferUsages::VERTEX,
                1 << 14,
            ),
            overlay_buffer: GrowBuffer::new(
                device,
                "c360 overlay segments",
                wgpu::BufferUsages::VERTEX,
                1 << 12,
            ),
            cube_buffer: GrowBuffer::new(
                device,
                "c360 view cube",
                wgpu::BufferUsages::VERTEX,
                1 << 14,
            ),
            meshes: HashMap::new(),
            curves: HashMap::new(),
            targets: None,
            draws: Vec::new(),
            stats: FrameStats::default(),
        }
    }

    fn body_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        buffer: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("c360 body bind group"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(BODY_STRIDE),
                }),
            }],
        })
    }

    /// The output format given to [`ViewportRenderer::new`].
    pub fn output_format(&self) -> wgpu::TextureFormat {
        self.output_format
    }

    /// Counters for the last prepared frame.
    pub fn stats(&self) -> FrameStats {
        self.stats
    }

    fn ensure_targets(&mut self, device: &wgpu::Device, size: [u32; 2]) {
        if self.targets.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let texture = |label, format, samples, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let attach = wgpu::TextureUsages::RENDER_ATTACHMENT;
        let sampled = wgpu::TextureUsages::TEXTURE_BINDING;
        let color = texture("c360 msaa color", COLOR_FORMAT, MSAA_SAMPLES, attach);
        let depth_usage = if self.silhouettes_supported {
            attach | sampled
        } else {
            attach
        };
        let depth = texture("c360 msaa depth", DEPTH_FORMAT, MSAA_SAMPLES, depth_usage);
        let resolved = texture("c360 resolved color", COLOR_FORMAT, 1, attach | sampled);
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: self.frame_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&resolved),
            },
        ];
        if self.silhouettes_supported {
            entries.push(wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&depth),
            });
        }
        let composite = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("c360 composite bind group"),
            layout: &self.composite_layout,
            entries: &entries,
        });
        self.targets = Some(Targets {
            size,
            color,
            depth,
            resolved,
            composite,
        });
    }

    /// Upload new or changed meshes and curve sets; free the ones the scene dropped.
    fn sync_geometry(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, scene: &Scene) -> u64 {
        let mut uploaded = 0u64;
        let mut make = |label: &str, usage: wgpu::BufferUsages, data: &[u8]| {
            uploaded += data.len() as u64;
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (data.len() as u64)
                    .next_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT)
                    .max(16),
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            if !data.is_empty() {
                queue.write_buffer(&buffer, 0, data);
            }
            buffer
        };
        self.meshes.retain(|id, gpu| {
            scene
                .meshes
                .get(id)
                .is_some_and(|m| Arc::ptr_eq(m, &gpu.source))
        });
        for (&id, mesh) in &scene.meshes {
            if self.meshes.contains_key(&id)
                || mesh.indices.is_empty() && mesh.edges.segments.is_empty()
            {
                continue;
            }
            let vertices = make(
                "c360 mesh vertices",
                wgpu::BufferUsages::VERTEX,
                bytemuck::cast_slice(&mesh.vertices),
            );
            let indices = make(
                "c360 mesh indices",
                wgpu::BufferUsages::INDEX,
                bytemuck::cast_slice(&mesh.indices),
            );
            let edges = (!mesh.edges.segments.is_empty()).then(|| {
                make(
                    "c360 mesh edges",
                    wgpu::BufferUsages::VERTEX,
                    bytemuck::cast_slice(&mesh.edges.segments),
                )
            });
            self.meshes.insert(
                id,
                GpuMesh {
                    source: mesh.clone(),
                    vertices,
                    indices,
                    edges,
                },
            );
        }
        self.curves.retain(|id, gpu| {
            scene
                .curve_sets
                .get(id)
                .is_some_and(|c| Arc::ptr_eq(&c.geometry, &gpu.source))
        });
        for (&id, set) in &scene.curve_sets {
            if self.curves.contains_key(&id) {
                continue;
            }
            let segments = &set.geometry.lines.segments;
            let buffer = (!segments.is_empty()).then(|| {
                make(
                    "c360 curve segments",
                    wgpu::BufferUsages::VERTEX,
                    bytemuck::cast_slice(segments),
                )
            });
            self.curves.insert(
                id,
                GpuCurves {
                    source: set.geometry.clone(),
                    segments: buffer,
                },
            );
        }
        uploaded
    }

    /// Upload changes and record the 3D pass for this frame into `encoder`. Call once per
    /// frame before [`ViewportRenderer::paint`].
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        input: &FrameInput<'_>,
    ) -> FrameStats {
        let size = [input.size[0].max(1), input.size[1].max(1)];
        self.ensure_targets(device, size);
        let uploaded = self.sync_geometry(device, queue, input.scene);

        let builder = FrameBuilder::new(input, size);
        let frame = builder.frame_uniform();
        queue.write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame));
        let built = builder.build(&self.meshes, &self.curves);
        self.instance_buffer
            .write(device, queue, bytemuck::cast_slice(&built.instances));
        self.overlay_buffer
            .write(device, queue, bytemuck::cast_slice(&built.overlay));
        self.cube_buffer
            .write(device, queue, bytemuck::cast_slice(&built.cube));
        if self
            .body_buffer
            .write(device, queue, bytemuck::cast_slice(&built.bodies))
        {
            self.body_bind_group =
                Self::body_bind_group(device, &self.body_layout, &self.body_buffer.buffer);
        }
        self.draws = built.draws;
        self.stats = FrameStats {
            uploaded_bytes: uploaded,
            ..built.stats
        };
        self.record(encoder);
        self.stats
    }

    fn record(&self, encoder: &mut wgpu::CommandEncoder) {
        let targets = self.targets.as_ref().expect("prepare creates the targets");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("c360 viewport 3D pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &targets.color,
                depth_slice: None,
                resolve_target: Some(&targets.resolved),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &targets.depth,
                // Reverse-Z: clear to the far plane at 0.
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.frame_bind_group, &[]);
        pass.set_bind_group(1, &self.body_bind_group, &[0]);
        for draw in &self.draws {
            match draw {
                Draw::Background => {
                    pass.set_pipeline(&self.background);
                    pass.draw(0..3, 0..1);
                }
                Draw::Mesh {
                    pipe,
                    mesh,
                    indices,
                    instances,
                } => {
                    let Some(gpu) = self.meshes.get(mesh).filter(|_| !indices.is_empty()) else {
                        continue;
                    };
                    pass.set_pipeline(match pipe {
                        MeshPipe::Opaque => &self.mesh_opaque,
                        MeshPipe::Transparent => &self.mesh_transparent,
                        MeshPipe::Highlight => &self.mesh_highlight,
                        MeshPipe::HighlightBehind => &self.mesh_highlight_behind,
                    });
                    pass.set_vertex_buffer(0, gpu.vertices.slice(..));
                    pass.set_vertex_buffer(1, self.instance_buffer.buffer.slice(..));
                    pass.set_index_buffer(gpu.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(indices.clone(), 0, instances.clone());
                }
                Draw::Grid => {
                    pass.set_pipeline(&self.grid);
                    pass.draw(0..3, 0..1);
                }
                Draw::Lines {
                    slot,
                    source,
                    segments,
                } => {
                    let buffer = match source {
                        LineSource::Edges(mesh) => {
                            self.meshes.get(mesh).and_then(|m| m.edges.as_ref())
                        }
                        LineSource::Curves(set) => {
                            self.curves.get(set).and_then(|c| c.segments.as_ref())
                        }
                        LineSource::Overlay => Some(&self.overlay_buffer.buffer),
                    };
                    let Some(buffer) = buffer else {
                        continue;
                    };
                    pass.set_pipeline(&self.lines);
                    pass.set_bind_group(1, &self.body_bind_group, &[slot * BODY_STRIDE as u32]);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..6, segments.clone());
                }
                Draw::CubeFaces {
                    slot,
                    rect,
                    vertices,
                } => {
                    pass.set_viewport(rect[0], rect[1], rect[2], rect[3], 0.0, 1.0);
                    pass.set_pipeline(&self.cube);
                    pass.set_bind_group(1, &self.body_bind_group, &[slot * BODY_STRIDE as u32]);
                    pass.set_vertex_buffer(0, self.cube_buffer.buffer.slice(..));
                    pass.draw(0..*vertices, 0..1);
                }
            }
        }
    }

    /// Composite the prepared frame into `pass`, whose viewport the caller has set to the
    /// viewport rectangle. Draws nothing before the first [`ViewportRenderer::prepare`].
    pub fn paint(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(targets) = &self.targets else {
            return;
        };
        pass.set_pipeline(&self.composite);
        pass.set_bind_group(0, &targets.composite, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The per-frame CPU work: uniforms, instance data and the draw list.
struct FrameBuilder<'a> {
    input: &'a FrameInput<'a>,
    size: [u32; 2],
    view: DMat4,
    proj: DMat4,
    depth: crate::camera::DepthRange,
}

#[derive(Default)]
struct Built {
    instances: Vec<InstanceRaw>,
    bodies: Vec<BodyUniform>,
    overlay: Vec<GpuSegment>,
    cube: Vec<CubeVertex>,
    draws: Vec<Draw>,
    stats: FrameStats,
}

impl Built {
    fn body(
        &mut self,
        model_view: DMat4,
        color: [f32; 4],
        params: [f32; 4],
        target: [f32; 2],
    ) -> u32 {
        self.bodies.push(BodyUniform {
            model_view: mat(model_view),
            color,
            params,
            target: [target[0], target[1], 0.0, 0.0],
            _pad: [[0.0; 4]; 9],
        });
        self.bodies.len() as u32 - 1
    }

    fn lines(&mut self, slot: u32, source: LineSource, range: Range<u32>) {
        self.stats.segments += u64::from(range.end - range.start);
        self.stats.draw_calls += 1;
        self.draws.push(Draw::Lines {
            slot,
            source,
            segments: range,
        });
    }

    fn mesh(&mut self, pipe: MeshPipe, mesh: MeshId, indices: Range<u32>, instances: Range<u32>) {
        self.stats.triangles += u64::from((indices.end - indices.start) / 3)
            * u64::from(instances.end - instances.start);
        self.stats.draw_calls += 1;
        self.draws.push(Draw::Mesh {
            pipe,
            mesh,
            indices,
            instances,
        });
    }
}

fn instance_raw(model_view: DMat4, color: [f32; 4], flags: u32) -> InstanceRaw {
    let linear_part = DMat3::from_mat4(model_view);
    let normal = linear_part.inverse().transpose();
    // A mirroring transform flips triangle winding; tell the shader so its two-sided
    // lighting does not mistake outward faces for back faces.
    let flags = if linear_part.determinant() < 0.0 {
        flags | FLAG_MIRRORED
    } else {
        flags
    };
    let col = |v: DVec3| [v.x as f32, v.y as f32, v.z as f32, 0.0];
    InstanceRaw {
        model_view: mat(model_view),
        normal_matrix: [col(normal.x_axis), col(normal.y_axis), col(normal.z_axis)],
        color,
        flags: [flags, 0, 0, 0],
    }
}

impl<'a> FrameBuilder<'a> {
    fn new(input: &'a FrameInput<'a>, size: [u32; 2]) -> Self {
        let camera = input.camera;
        let depth = camera.depth_range(input.scene.bounds());
        let aspect = f64::from(size[0]) / f64::from(size[1]);
        Self {
            input,
            size,
            view: camera.view_matrix(),
            proj: camera.projection_matrix(aspect, depth),
            depth,
        }
    }

    fn ortho(&self) -> bool {
        self.input.camera.projection == Projection::Orthographic
    }

    fn frame_uniform(&self) -> FrameUniform {
        let opts = self.input.options;
        let camera = self.input.camera;
        let v4 = |v: DVec3, w: f32| [v.x as f32, v.y as f32, v.z as f32, w];
        let light = |x: f64, y: f64, z: f64, i: f32| v4(DVec3::new(x, y, z).normalize(), i);

        // Ground grid on the plane through the origin perpendicular to the up axis.
        let normal = camera.up_vector();
        let to_world = camera.cube_to_world();
        let (u, v) = (to_world * DVec3::X, to_world * DVec3::Z);
        let target = self.input.camera.target;
        let on_plane = target - normal * target.dot(normal);
        let wanted = camera.focal_height() / 15.0;
        let level = wanted.max(1e-9).log10();
        let minor = 10f64.powf(level.floor());
        let minor_fade = 1.0 - (level - level.floor());
        // Snap the pattern origin to a coarse multiple so lines do not swim while panning,
        // and keep the f32 offsets inside the shader small.
        let snap = minor * 100.0;
        let origin = u * (on_plane.dot(u) / snap).round() * snap
            + v * (on_plane.dot(v) / snap).round() * snap;
        let origin_view = self.view.transform_point3(origin);
        let rot = |d: DVec3| self.view.transform_vector3(d).normalize();
        let grid_visible = opts.show_grid;
        let fade_radius = camera.focal_height() * 2.5;
        let grid_color = linear([0.45, 0.48, 0.52]);
        let major_color = linear([0.32, 0.35, 0.40]);
        let bias = if self.ortho() { 4e-4 } else { 8e-4 };
        let silhouettes = opts.silhouettes && opts.visual_style != VisualStyle::Wireframe;

        FrameUniform {
            proj: mat(self.proj),
            inv_proj: mat(self.proj.inverse()),
            viewport: [
                self.size[0] as f32,
                self.size[1] as f32,
                self.input.pixels_per_point,
                if self.ortho() { 1.0 } else { 0.0 },
            ],
            key_light: light(-0.45, 0.65, 0.6, 0.55),
            fill_light: light(0.7, 0.05, 0.45, 0.22),
            rim_light: light(0.1, 0.4, -0.9, 0.16),
            sky: rgba([0.42, 0.43, 0.45], 0.0),
            ground: rgba([0.24, 0.24, 0.25], 0.0),
            bg_top: rgba(linear(opts.background[0]), 1.0),
            bg_bottom: rgba(linear(opts.background[1]), 1.0),
            grid_origin: v4(origin_view, if grid_visible { 1.0 } else { 0.0 }),
            grid_u: v4(rot(u), minor as f32),
            grid_v: v4(rot(v), 10.0),
            grid_normal: v4(rot(normal), fade_radius as f32),
            grid_minor: rgba(grid_color, minor_fade.clamp(0.0, 1.0) as f32),
            grid_major: rgba(major_color, 1.0),
            silhouette: rgba(linear(opts.edge_color), if silhouettes { 0.9 } else { 0.0 }),
            section: match self.input.scene.section {
                Some(plane) => {
                    let n = rot(plane.normal);
                    let p = self.view.transform_point3(plane.point);
                    v4(n, -n.dot(p) as f32)
                }
                None => [0.0; 4],
            },
            section_cap: rgba(linear(SECTION_CAP), 1.0),
            depth: [
                self.depth.near as f32,
                self.depth.near as f32,
                if self.depth.far.is_finite() {
                    self.depth.far as f32
                } else {
                    0.0
                },
                bias,
            ],
        }
    }

    fn build(
        &self,
        meshes: &HashMap<MeshId, GpuMesh>,
        curves: &HashMap<CurveSetId, GpuCurves>,
    ) -> Built {
        let input = self.input;
        let scene = input.scene;
        let opts = input.options;
        let selection = &scene.selection;
        let target = [self.size[0] as f32, self.size[1] as f32];
        let mut out = Built::default();
        out.draws.push(Draw::Background);
        out.stats.draw_calls += 1;

        let state = |item: SceneItem| {
            if selection.selected.contains(&item) {
                Some(FLAG_SELECTED)
            } else if selection.hovered == Some(item) {
                Some(FLAG_HOVERED)
            } else {
                None
            }
        };

        // Visible instances with their model-view matrices.
        struct Visible<'s> {
            id: crate::scene::InstanceId,
            mesh: MeshId,
            model_view: DMat4,
            style: &'s crate::scene::BodyStyle,
            depth: f64,
            uncut: u32,
        }
        let mut visible = Vec::new();
        for (id, inst) in scene.instances() {
            if !inst.style.visible || !meshes.contains_key(&inst.mesh) {
                continue;
            }
            let Some((m, _)) = scene.instance_matrix(inst) else {
                continue;
            };
            let model_view = self.view * m;
            visible.push(Visible {
                id,
                mesh: inst.mesh,
                model_view,
                style: &inst.style,
                depth: -model_view.w_axis.z,
                uncut: if scene.is_sectioned(id) {
                    0
                } else {
                    FLAG_UNCUT
                },
            });
        }

        let shaded = opts.visual_style != VisualStyle::Wireframe;
        // Whole-body selection and hover tint the body colour towards the highlight colour.
        let (select_tint, hover_tint) = (linear(opts.selection_color), linear(opts.hover_color));
        let body_color = |v: &Visible<'_>| {
            let base = linear(v.style.color);
            let color = match state(SceneItem::Body(v.id)) {
                Some(FLAG_SELECTED) => mix(base, select_tint, 0.55),
                Some(_) => mix(base, hover_tint, 0.35),
                None => base,
            };
            rgba(color, v.style.opacity.clamp(0.0, 1.0))
        };
        let body_flags = |v: &Visible<'_>| state(SceneItem::Body(v.id)).unwrap_or(0) | v.uncut;

        // Opaque bodies: one instanced draw per mesh.
        if shaded {
            let mut groups: BTreeMap<MeshId, Vec<InstanceRaw>> = BTreeMap::new();
            for v in visible.iter().filter(|v| v.style.opacity >= 0.999) {
                groups.entry(v.mesh).or_default().push(instance_raw(
                    v.model_view,
                    body_color(v),
                    body_flags(v),
                ));
            }
            for (mesh, raws) in groups {
                let start = out.instances.len() as u32;
                out.instances.extend(raws);
                let count = meshes[&mesh].source.indices.len() as u32;
                if count == 0 {
                    // Edge-only geometry (e.g. a wire body) has nothing to shade.
                    out.instances.truncate(start as usize);
                    continue;
                }
                out.mesh(
                    MeshPipe::Opaque,
                    mesh,
                    0..count,
                    start..out.instances.len() as u32,
                );
            }
        }

        out.draws.push(Draw::Grid);
        out.stats.draw_calls += 1;

        // Edges.
        let edge_color = rgba(linear(opts.edge_color), 1.0);
        let draw_edges = |v: &Visible<'_>| match opts.visual_style {
            VisualStyle::Shaded => false,
            VisualStyle::ShadedWithEdges => v.style.show_edges,
            VisualStyle::Wireframe => true,
        };
        for v in &visible {
            let mesh = &meshes[&v.mesh];
            if draw_edges(v) && mesh.edges.is_some() {
                let slot = out.body(v.model_view, edge_color, [1.0, 0.0, 0.0, 0.0], target);
                // Body edges are cut by a section plane, unless their instance is left
                // whole; curves are not.
                if v.uncut == 0 {
                    out.bodies[slot as usize].target[2] = 1.0;
                }
                out.lines(
                    slot,
                    LineSource::Edges(v.mesh),
                    0..mesh.source.edges.segments.len() as u32,
                );
            }
        }
        for (&id, set) in &scene.curve_sets {
            let Some(gpu) = curves.get(&id).filter(|_| set.visible) else {
                continue;
            };
            if gpu.segments.is_some() {
                let mv = self.view * DMat4::from_translation(set.geometry.origin);
                let slot = out.body(
                    mv,
                    rgba(linear(set.color), 1.0),
                    [set.width, 0.0, 0.0, 0.0],
                    target,
                );
                out.lines(
                    slot,
                    LineSource::Curves(id),
                    0..gpu.source.lines.segments.len() as u32,
                );
            }
        }

        // Transparent bodies, back to front.
        if shaded {
            let mut transparent: Vec<&Visible<'_>> =
                visible.iter().filter(|v| v.style.opacity < 0.999).collect();
            transparent.sort_by(|a, b| b.depth.total_cmp(&a.depth));
            for v in transparent {
                if meshes[&v.mesh].source.indices.is_empty() {
                    continue;
                }
                let start = out.instances.len() as u32;
                out.instances
                    .push(instance_raw(v.model_view, body_color(v), body_flags(v)));
                let count = meshes[&v.mesh].source.indices.len() as u32;
                out.mesh(MeshPipe::Transparent, v.mesh, 0..count, start..start + 1);
            }
        }

        // Selection and hover highlights for faces, edges, vertices and curves. Hover is
        // drawn after selection so it stays visible on selected items.
        let mut items: Vec<(SceneItem, u32)> = selection
            .selected
            .iter()
            .map(|&i| (i, FLAG_SELECTED))
            .collect();
        if let Some(h) = selection
            .hovered
            .filter(|h| !selection.selected.contains(h))
        {
            items.push((h, FLAG_HOVERED));
        }
        let find = |id| visible.iter().find(|v| v.id == id);
        for (item, flag) in items {
            let (color, alpha) = if flag == FLAG_SELECTED {
                (linear(opts.selection_color), 0.6)
            } else {
                (linear(opts.hover_color), 0.3)
            };
            match item {
                SceneItem::Face { instance, face } if shaded => {
                    let Some(v) = find(instance) else { continue };
                    let Some(range) = find_range(&meshes[&v.mesh].source.faces, face) else {
                        continue;
                    };
                    let start = out.instances.len() as u32;
                    out.instances.push(instance_raw(
                        v.model_view,
                        rgba(color, alpha),
                        FLAG_HIGHLIGHT | v.uncut,
                    ));
                    let pipe = if v.style.opacity < 0.999 {
                        MeshPipe::HighlightBehind
                    } else {
                        MeshPipe::Highlight
                    };
                    out.mesh(pipe, v.mesh, range_of(range), start..start + 1);
                }
                SceneItem::Edge { instance, edge } => {
                    let Some(v) = find(instance) else { continue };
                    let Some(range) = find_range(&meshes[&v.mesh].source.edges.ranges, edge) else {
                        continue;
                    };
                    let slot = out.body(
                        v.model_view,
                        rgba(color, 1.0),
                        [3.0, 4e-4, 0.0, 0.0],
                        target,
                    );
                    // A highlighted edge is cut like the edge itself.
                    if v.uncut == 0 {
                        out.bodies[slot as usize].target[2] = 1.0;
                    }
                    out.lines(
                        slot,
                        LineSource::Edges(v.mesh),
                        range.start..range.start + range.count,
                    );
                }
                SceneItem::Vertex { instance, vertex } => {
                    let Some(v) = find(instance) else { continue };
                    let Some(&(_, p)) = meshes[&v.mesh]
                        .source
                        .points
                        .iter()
                        .find(|(id, _)| *id == vertex)
                    else {
                        continue;
                    };
                    let start = out.overlay.len() as u32;
                    out.overlay.push(GpuSegment {
                        a: p.to_array(),
                        b: p.to_array(),
                    });
                    let slot = out.body(
                        v.model_view,
                        rgba(color, 1.0),
                        [7.0, 1e-3, 0.0, 0.0],
                        target,
                    );
                    if v.uncut == 0 {
                        out.bodies[slot as usize].target[2] = 1.0;
                    }
                    out.lines(slot, LineSource::Overlay, start..start + 1);
                }
                SceneItem::Curve { set, curve } => {
                    let Some(entry) = scene.curve_sets.get(&set).filter(|s| s.visible) else {
                        continue;
                    };
                    let Some(range) = find_range(&entry.geometry.lines.ranges, curve) else {
                        continue;
                    };
                    let mv = self.view * DMat4::from_translation(entry.geometry.origin);
                    let slot = out.body(
                        mv,
                        rgba(color, 1.0),
                        [entry.width + 1.5, 4e-4, 0.0, 0.0],
                        target,
                    );
                    out.lines(
                        slot,
                        LineSource::Curves(set),
                        range.start..range.start + range.count,
                    );
                }
                // Whole bodies are tinted through their instance flags above.
                SceneItem::Body(_) | SceneItem::Face { .. } => {}
            }
        }

        if opts.show_view_cube {
            self.view_cube(&mut out);
        }
        out
    }

    fn view_cube(&self, out: &mut Built) {
        let opts = self.input.options;
        let (x, y, side) = viewcube::view_cube_rect(self.size, self.input.pixels_per_point);
        if side < 8.0 {
            return;
        }
        let m = viewcube::cube_matrix(self.input.camera);
        out.cube = viewcube::face_vertices(
            opts.view_cube_hover,
            rgba(linear([0.90, 0.91, 0.93]), 0.92),
            rgba(linear(opts.hover_color), 0.95),
        );
        let cube_slot = out.body(m, [1.0; 4], [0.0; 4], [side, side]);
        out.draws.push(Draw::CubeFaces {
            slot: cube_slot,
            rect: [x, y, side, side],
            vertices: out.cube.len() as u32,
        });
        out.stats.draw_calls += 1;
        let start = out.overlay.len() as u32;
        out.overlay.extend(
            viewcube::line_segments(self.input.camera)
                .into_iter()
                .map(|(a, b)| GpuSegment {
                    a: a.to_array(),
                    b: b.to_array(),
                }),
        );
        let slot = out.body(
            m,
            rgba(linear([0.25, 0.27, 0.30]), 1.0),
            [1.2, 0.0, 1.0, 1.0],
            [side, side],
        );
        out.lines(slot, LineSource::Overlay, start..out.overlay.len() as u32);
    }
}

fn range_of(r: IdRange) -> Range<u32> {
    r.start..r.start + r.count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_conversion() {
        assert_eq!(srgb_to_linear(0.0), 0.0);
        assert!((srgb_to_linear(1.0) - 1.0).abs() < 1e-6);
        assert!((srgb_to_linear(0.5) - 0.2140).abs() < 1e-3);
    }

    #[test]
    fn uniform_layouts_match_the_shader() {
        // 2 matrices + 18 vec4 in the WGSL `Frame` struct.
        assert_eq!(std::mem::size_of::<FrameUniform>(), 2 * 64 + 18 * 16);
        assert_eq!(std::mem::size_of::<InstanceRaw>(), 144);
        assert_eq!(std::mem::size_of::<GpuVertex>(), 20);
    }
}
