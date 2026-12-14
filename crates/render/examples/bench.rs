//! Frame-time benchmark: renders a heavy scene offscreen and reports timings.
//!
//! ```sh
//! cargo run --release -p c360-render --example bench -- [triangles] [width height] [frames]
//! ```
//!
//! Three scenes with the same triangle budget are measured: one big mesh, the same budget
//! spread over 64 instances of one mesh (instanced in a single draw), and an assembly of
//! 300 different components (300 meshes, one draw each; the M4 performance check). Frame times
//! include waiting for the GPU, so they are an upper bound on what a windowed app sees.

use std::time::Instant;

use c360_core_math::{Point3, Vector3, nalgebra};
use c360_render::{
    BodyStyle, Camera, EdgePolyline, FrameInput, HeadlessRenderer, MSAA_SAMPLES, MeshData, Scene,
    StandardView, ViewOptions, glam::DVec2,
};

/// A UV sphere with about `triangles` triangles, split into 8 faces by longitude, with
/// the face boundaries as edges.
fn sphere(centre: Point3, radius: f64, triangles: usize) -> MeshData {
    let rings = ((triangles as f64 / 4.0).sqrt() as u32).max(4);
    let segments = (2 * rings).next_multiple_of(8);
    let mut mesh = MeshData::default();
    for r in 0..=rings {
        let theta = std::f64::consts::PI * f64::from(r) / f64::from(rings);
        for s in 0..=segments {
            let phi = std::f64::consts::TAU * f64::from(s) / f64::from(segments);
            let n = Vector3::new(
                theta.sin() * phi.cos(),
                theta.cos(),
                theta.sin() * phi.sin(),
            );
            mesh.positions.push(centre + n * radius);
            mesh.normals.push(n);
        }
    }
    let at = |r: u32, s: u32| r * (segments + 1) + s;
    for r in 0..rings {
        for s in 0..segments {
            let face = s * 8 / segments;
            mesh.indices
                .extend_from_slice(&[at(r, s), at(r + 1, s + 1), at(r + 1, s)]);
            mesh.indices
                .extend_from_slice(&[at(r, s), at(r, s + 1), at(r + 1, s + 1)]);
            mesh.face_ids.extend_from_slice(&[face, face]);
        }
    }
    for k in 0..8 {
        let s = k * segments / 8;
        mesh.edges.push(EdgePolyline {
            id: k,
            points: (0..=rings)
                .map(|r| mesh.positions[at(r, s) as usize])
                .collect(),
        });
    }
    mesh
}

fn measure(
    renderer: &mut HeadlessRenderer,
    name: &str,
    scene: &Scene,
    size: [u32; 2],
    frames: u32,
) {
    let mut camera = Camera::new();
    camera.set_view(StandardView::Home);
    let viewport = DVec2::new(f64::from(size[0]), f64::from(size[1]));
    camera.fit(scene.bounds().expect("scene is not empty"), viewport);
    let options = ViewOptions::default();

    // The first frame uploads the geometry.
    let start = Instant::now();
    let input = FrameInput {
        scene,
        camera: &camera,
        options: &options,
        size,
        pixels_per_point: 1.0,
    };
    let first = renderer.render_only(&input).expect("render");
    let upload = start.elapsed();

    let mut times = Vec::with_capacity(frames as usize);
    for i in 0..frames {
        // Orbit a little every frame so nothing can be cached between frames.
        camera.orbit(
            DVec2::new(3.0, if i % 2 == 0 { 1.0 } else { -1.0 }),
            viewport,
        );
        let input = FrameInput {
            scene,
            camera: &camera,
            options: &options,
            size,
            pixels_per_point: 1.0,
        };
        let t = Instant::now();
        renderer.render_only(&input).expect("render");
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    let p95 = times[(times.len() * 95 / 100).min(times.len() - 1)];
    println!(
        "{name}: {} triangles, {} draw calls | first frame (upload) {:.0} ms | mean {:.2} ms ({:.0} fps), median {:.2} ms, p95 {:.2} ms",
        first.triangles,
        first.draw_calls,
        upload.as_secs_f64() * 1000.0,
        mean,
        1000.0 / mean,
        times[times.len() / 2],
        p95
    );
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let triangles: usize = args
        .get(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(1_000_000);
    let width = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1920);
    let height = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(1080);
    let frames: u32 = args
        .get(4)
        .and_then(|s| s.parse().ok())
        .unwrap_or(60)
        .max(1);

    let mut renderer = HeadlessRenderer::new()?;
    let info = renderer.adapter_info().clone();
    println!(
        "adapter: {} ({:?}, {}) at {width}x{height}, {}x MSAA",
        info.name, info.backend, info.driver_info, MSAA_SAMPLES
    );

    // Warm up: allocate the render targets for this size and let the driver compile its
    // pipelines, so the first scene's upload time is comparable with the second's.
    let mut warm = Scene::new();
    warm.add_body(&sphere(Point3::origin(), 1.0, 1_000))?;
    measure(&mut renderer, "warm-up", &warm, [width, height], 1);

    let mut big = Scene::new();
    big.add_body(&sphere(Point3::origin(), 100.0, triangles))?;
    measure(&mut renderer, "one mesh", &big, [width, height], frames);

    let mut many = Scene::new();
    let mesh = many.add_mesh(&sphere(Point3::origin(), 10.0, triangles / 64))?;
    for i in 0..64 {
        let (x, z) = (f64::from(i % 8) * 25.0, f64::from(i / 8) * 25.0);
        many.add_instance(
            mesh,
            nalgebra::convert(nalgebra::Translation3::new(x, 10.0, z)),
            BodyStyle::default(),
        )?;
    }
    measure(
        &mut renderer,
        "64 instances",
        &many,
        [width, height],
        frames,
    );

    // 300 components, each its own mesh (no instancing), on a 20 × 15 grid.
    let mut assembly = Scene::new();
    for i in 0..300u32 {
        let (x, z) = (f64::from(i % 20) * 25.0, f64::from(i / 20) * 25.0);
        assembly.add_body(&sphere(Point3::new(x, 10.0, z), 10.0, triangles / 300))?;
    }
    measure(
        &mut renderer,
        "300 components",
        &assembly,
        [width, height],
        frames,
    );
    Ok(())
}
