//! Rendering without a window: for snapshot tests, thumbnails and benchmarks.
//!
//! [`HeadlessRenderer`] creates its own wgpu device (any adapter, including software
//! Vulkan such as Mesa's lavapipe) and renders a [`FrameInput`] into an [`Image`].
//! `WGPU_BACKEND` and `WGPU_POWER_PREF` select the adapter as usual for wgpu.

use std::path::Path;

use crate::gpu::{FrameInput, FrameStats, ViewportRenderer};

/// Output format of headless renders (8-bit sRGB RGBA).
pub const HEADLESS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Why headless rendering failed.
#[derive(Debug, thiserror::Error)]
pub enum HeadlessError {
    /// No GPU or software adapter is available (e.g. no Vulkan driver installed).
    #[error("no graphics adapter available: {0}")]
    NoAdapter(String),
    /// The adapter refused to create a device.
    #[error("could not create a device: {0}")]
    Device(String),
    /// Reading the image back failed.
    #[error("reading back the frame failed: {0}")]
    Readback(String),
    /// PNG encoding or decoding failed.
    #[error("PNG error: {0}")]
    Png(String),
    /// File I/O failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// An 8-bit sRGB RGBA image, rows top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub pixels: Vec<u8>,
}

/// How much two images differ.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageDiff {
    /// Largest per-channel difference (0..=255).
    pub max_channel: u8,
    /// Fraction of pixels with any channel differing by more than the threshold given to
    /// [`Image::diff`].
    pub mismatched: f64,
}

impl Image {
    /// The RGBA value at `(x, y)`.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = 4 * (y as usize * self.width as usize + x as usize);
        [
            self.pixels[i],
            self.pixels[i + 1],
            self.pixels[i + 2],
            self.pixels[i + 3],
        ]
    }

    /// Encode as PNG.
    pub fn encode_png(&self) -> Result<Vec<u8>, HeadlessError> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        let mut writer = encoder
            .write_header()
            .map_err(|e| HeadlessError::Png(e.to_string()))?;
        writer
            .write_image_data(&self.pixels)
            .map_err(|e| HeadlessError::Png(e.to_string()))?;
        writer
            .finish()
            .map_err(|e| HeadlessError::Png(e.to_string()))?;
        Ok(out)
    }

    /// Write a PNG file.
    pub fn write_png(&self, path: impl AsRef<Path>) -> Result<(), HeadlessError> {
        std::fs::write(path, self.encode_png()?)?;
        Ok(())
    }

    /// Decode an 8-bit RGBA or RGB PNG.
    pub fn decode_png(bytes: &[u8]) -> Result<Self, HeadlessError> {
        let err = |e: png::DecodingError| HeadlessError::Png(e.to_string());
        let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(err)?;
        let mut buf = vec![0; reader.output_buffer_size().unwrap_or(0)];
        let info = reader.next_frame(&mut buf).map_err(err)?;
        let pixels = match info.color_type {
            png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
            png::ColorType::Rgb => buf[..info.buffer_size()]
                .chunks_exact(3)
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
            other => {
                return Err(HeadlessError::Png(format!(
                    "unsupported colour type {other:?}"
                )));
            }
        };
        Ok(Self {
            width: info.width,
            height: info.height,
            pixels,
        })
    }

    /// Compare with another image of the same size. Pixels whose channels all differ by at
    /// most `threshold` count as matching. Returns `None` if the sizes differ.
    pub fn diff(&self, other: &Self, threshold: u8) -> Option<ImageDiff> {
        if (self.width, self.height) != (other.width, other.height) {
            return None;
        }
        let mut max_channel = 0u8;
        let mut mismatched = 0usize;
        for (a, b) in self
            .pixels
            .chunks_exact(4)
            .zip(other.pixels.chunks_exact(4))
        {
            let d = a
                .iter()
                .zip(b)
                .map(|(x, y)| x.abs_diff(*y))
                .max()
                .unwrap_or(0);
            max_channel = max_channel.max(d);
            if d > threshold {
                mismatched += 1;
            }
        }
        let total = (self.width as usize * self.height as usize).max(1);
        Some(ImageDiff {
            max_channel,
            mismatched: mismatched as f64 / total as f64,
        })
    }
}

/// A renderer with its own device. See the [module docs](self).
#[derive(Debug)]
pub struct HeadlessRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    adapter_info: wgpu::AdapterInfo,
    renderer: ViewportRenderer,
}

impl HeadlessRenderer {
    /// Pick an adapter and create the device.
    pub fn new() -> Result<Self, HeadlessError> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::from_env().unwrap_or_default(),
            ..Default::default()
        }))
        .map_err(|e| HeadlessError::NoAdapter(e.to_string()))?;
        let adapter_info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("c360 headless device"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|e| HeadlessError::Device(e.to_string()))?;
        let renderer = ViewportRenderer::new(&device, HEADLESS_FORMAT, 1);
        Ok(Self {
            device,
            queue,
            adapter_info,
            renderer,
        })
    }

    /// The adapter in use (name, backend, driver).
    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.adapter_info
    }

    /// The device, for benchmarks that drive [`HeadlessRenderer::render_only`] themselves.
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// Render a frame and read it back.
    pub fn render(&mut self, input: &FrameInput<'_>) -> Result<Image, HeadlessError> {
        let [width, height] = [input.size[0].max(1), input.size[1].max(1)];
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("c360 headless target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HEADLESS_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let input = FrameInput {
            size: [width, height],
            ..*input
        };
        self.renderer
            .prepare(&self.device, &self.queue, &mut encoder, &input);
        self.composite(&mut encoder, &view);

        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("c360 headless readback"),
            size: u64::from(row) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            target.size(),
        );
        self.queue.submit([encoder.finish()]);

        let (tx, rx) = std::sync::mpsc::channel();
        readback.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| HeadlessError::Readback(e.to_string()))?;
        rx.recv()
            .map_err(|e| HeadlessError::Readback(e.to_string()))?
            .map_err(|e| HeadlessError::Readback(e.to_string()))?;
        let data = readback
            .get_mapped_range(..)
            .map_err(|e| HeadlessError::Readback(e.to_string()))?;
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height as usize {
            let start = y * row as usize;
            pixels.extend_from_slice(&data[start..start + width as usize * 4]);
        }
        drop(data);
        readback.unmap();
        Ok(Image {
            width,
            height,
            pixels,
        })
    }

    /// Render a frame into an internal target without reading it back, and wait for the
    /// GPU to finish. Used to time frames.
    pub fn render_only(&mut self, input: &FrameInput<'_>) -> Result<FrameStats, HeadlessError> {
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("c360 headless bench target"),
            size: wgpu::Extent3d {
                width: input.size[0].max(1),
                height: input.size[1].max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HEADLESS_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let stats = self
            .renderer
            .prepare(&self.device, &self.queue, &mut encoder, input);
        self.composite(&mut encoder, &view);
        self.queue.submit([encoder.finish()]);
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| HeadlessError::Readback(e.to_string()))?;
        Ok(stats)
    }

    fn composite(&self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("c360 headless composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        self.renderer.paint(&mut pass);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_round_trip_and_diff() {
        let image = Image {
            width: 3,
            height: 2,
            pixels: (0..24).map(|i| (i * 10) as u8).collect(),
        };
        let decoded = Image::decode_png(&image.encode_png().unwrap()).unwrap();
        assert_eq!(decoded, image);
        assert_eq!(image.pixel(1, 1), [160, 170, 180, 190]);
        let mut other = image.clone();
        other.pixels[0] = 5;
        let d = image.diff(&other, 2).unwrap();
        assert_eq!(d.max_channel, 5);
        assert!((d.mismatched - 1.0 / 6.0).abs() < 1e-12);
        assert_eq!(image.diff(&image, 0).unwrap().mismatched, 0.0);
        let small = Image {
            width: 1,
            height: 1,
            pixels: vec![0; 4],
        };
        assert!(image.diff(&small, 0).is_none());
    }
}
