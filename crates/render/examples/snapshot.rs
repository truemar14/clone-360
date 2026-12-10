//! Render a demo scene to a PNG without a window.
//!
//! ```sh
//! cargo run -p c360-render --example snapshot -- out.png [width height]
//! ```

use c360_core_math::{Point3, nalgebra};
use c360_render::{
    BodyStyle, Camera, Curve, CurveSet, FrameInput, HeadlessRenderer, MeshData, Scene, SceneItem,
    StandardView, ViewOptions, glam::DVec2,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).map_or("snapshot.png", String::as_str);
    let width = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1280);
    let height = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(800);

    let mut scene = Scene::new();
    let cube = scene.add_body(&MeshData::cuboid(
        Point3::new(-25.0, 0.0, -25.0),
        Point3::new(25.0, 50.0, 25.0),
    ))?;
    let cylinder = scene.add_mesh(&MeshData::cylinder(
        Point3::new(0.0, 0.0, 0.0),
        12.0,
        40.0,
        1,
        64,
    ))?;
    scene.add_instance(
        cylinder,
        nalgebra::convert(nalgebra::Translation3::new(55.0, 0.0, 0.0)),
        BodyStyle::default(),
    )?;
    let glass = scene.add_mesh(&MeshData::cuboid(
        Point3::new(-15.0, 0.0, -15.0),
        Point3::new(15.0, 30.0, 15.0),
    ))?;
    scene.add_instance(
        glass,
        nalgebra::convert(nalgebra::Translation3::new(-60.0, 0.0, 10.0)),
        BodyStyle {
            color: [0.55, 0.75, 0.95],
            opacity: 0.45,
            ..Default::default()
        },
    )?;
    let sketch = scene.add_curves(&CurveSet {
        curves: vec![Curve {
            id: 0,
            points: (0..=48)
                .map(|i| {
                    let a = std::f64::consts::TAU * f64::from(i) / 48.0;
                    Point3::new(10.0 + 30.0 * a.cos(), 0.0, 55.0 + 15.0 * a.sin())
                })
                .collect(),
        }],
        color: [0.05, 0.35, 0.85],
        width: 1.5,
        visible: true,
    })?;
    scene.selection.selected.insert(SceneItem::Face {
        instance: cube,
        face: 5,
    });
    scene.selection.hovered = Some(SceneItem::Curve {
        set: sketch,
        curve: 0,
    });

    let mut camera = Camera::new();
    camera.set_view(StandardView::Home);
    let viewport = DVec2::new(f64::from(width), f64::from(height));
    camera.fit(scene.bounds().expect("scene is not empty"), viewport);

    let mut renderer = HeadlessRenderer::new()?;
    let info = renderer.adapter_info();
    eprintln!(
        "adapter: {} ({:?}, {})",
        info.name, info.backend, info.driver
    );
    let options = ViewOptions::default();
    let image = renderer.render(&FrameInput {
        scene: &scene,
        camera: &camera,
        options: &options,
        size: [width, height],
        pixels_per_point: 1.0,
    })?;
    image.write_png(path)?;
    eprintln!("wrote {path} ({width}x{height})");
    Ok(())
}
