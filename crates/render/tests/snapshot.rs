//! GPU snapshot tests: render known scenes headless and compare against PNGs in
//! `tests/snapshots/`.
//!
//! These need a wgpu adapter. Without one they are skipped (CONTRIBUTING: tests must not
//! need a GPU), unless `C360_REQUIRE_GPU=1` is set, as in the CI job that runs them on
//! Mesa's lavapipe software Vulkan driver. Set `C360_UPDATE_SNAPSHOTS=1` to rewrite the
//! reference images after an intentional visual change. On a mismatch the rendered image
//! is written to `target/snapshots/` for inspection.

use std::path::PathBuf;

use c360_core_math::Point3;
use c360_render::{
    Camera, FrameInput, HeadlessRenderer, Image, MeshData, PickOptions, Projection, Scene,
    SceneItem, StandardView, ViewOptions, glam::DVec2, pick,
};

const W: u32 = 320;
const H: u32 = 240;

/// A headless renderer, or `None` to skip. The reference images come from Mesa's
/// lavapipe on Vulkan; on other adapters only the driver-independent content checks run.
fn renderer() -> Option<(HeadlessRenderer, bool)> {
    match HeadlessRenderer::new() {
        Ok(r) => {
            let info = r.adapter_info().clone();
            eprintln!(
                "adapter: {} ({:?}, {})",
                info.name, info.backend, info.driver
            );
            // The OpenGL fallback draws no silhouettes, so it is not compared either.
            let reference = info.name.contains("llvmpipe")
                && info.backend == c360_render::wgpu::Backend::Vulkan;
            Some((r, reference))
        }
        Err(err) if std::env::var_os("C360_REQUIRE_GPU").is_some() => {
            panic!("C360_REQUIRE_GPU is set but no adapter is available: {err}")
        }
        Err(err) => {
            eprintln!("skipping GPU snapshot test: {err}");
            None
        }
    }
}

fn cube_scene() -> (Scene, Camera) {
    let mut scene = Scene::new();
    scene
        .add_body(&MeshData::cuboid(
            Point3::new(-10.0, 0.0, -10.0),
            Point3::new(10.0, 20.0, 10.0),
        ))
        .unwrap();
    let mut camera = Camera::new();
    camera.set_view(StandardView::Home);
    camera.fit(
        scene.bounds().unwrap(),
        DVec2::new(f64::from(W), f64::from(H)),
    );
    (scene, camera)
}

fn render(
    renderer: &mut HeadlessRenderer,
    scene: &Scene,
    camera: &Camera,
    options: &ViewOptions,
) -> Image {
    renderer
        .render(&FrameInput {
            scene,
            camera,
            options,
            size: [W, H],
            pixels_per_point: 1.0,
        })
        .unwrap()
}

fn compare(name: &str, image: &Image, reference_adapter: bool) {
    if !reference_adapter {
        eprintln!("{name}: not comparing against the lavapipe reference on this adapter");
        return;
    }
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
    let reference = dir.join(format!("{name}.png"));
    if !reference.exists() && std::env::var_os("C360_REQUIRE_GPU").is_some() {
        panic!("{name}: reference {} is missing", reference.display());
    }
    if std::env::var_os("C360_UPDATE_SNAPSHOTS").is_some() || !reference.exists() {
        image.write_png(&reference).unwrap();
        eprintln!("wrote reference {}", reference.display());
        return;
    }
    let expected = Image::decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    // Rasterisers differ in sub-pixel coverage and in shading precision; allow small
    // per-channel differences everywhere and larger ones along a few edge pixels.
    let diff = image.diff(&expected, 24).expect("snapshot size changed");
    if diff.mismatched > 0.01 {
        let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
        std::fs::create_dir_all(&out).unwrap();
        let actual = out.join(format!("{name}.actual.png"));
        image.write_png(&actual).unwrap();
        panic!(
            "{name}: {:.2}% of pixels differ (max channel delta {}); rendered image at {}",
            diff.mismatched * 100.0,
            diff.max_channel,
            actual.display()
        );
    }
}

fn is_background(p: [u8; 4]) -> bool {
    // The background is a light blue-grey gradient; bodies are mid grey.
    p[2] > 180 && p[2] >= p[0]
}

#[test]
fn shaded_cube() {
    let Some((mut renderer, reference)) = renderer() else {
        return;
    };
    let (scene, camera) = cube_scene();
    let image = render(&mut renderer, &scene, &camera, &ViewOptions::default());

    // Content checks that hold on any driver, independent of the reference image.
    let centre = image.pixel(W / 2, H / 2);
    assert!(!is_background(centre), "no body at the centre: {centre:?}");
    let corner = image.pixel(2, H - 3);
    assert!(is_background(corner), "unexpected corner colour {corner:?}");
    // The ViewCube occupies the top-right corner.
    let (x, y, side) = c360_render::view_cube_rect([W, H], 1.0);
    // Sample the middle of the FRONT face (left of the cube's central vertical edge).
    let cube = image.pixel((x + side * 0.38) as u32, (y + side * 0.62) as u32);
    assert!(cube[0] > 150 && cube[0] < 250, "no ViewCube: {cube:?}");
    compare("shaded_cube", &image, reference);
}

#[test]
fn selection_highlight_matches_picking() {
    let Some((mut renderer, reference)) = renderer() else {
        return;
    };
    let (mut scene, camera) = cube_scene();
    let viewport = DVec2::new(f64::from(W), f64::from(H));
    // Pick the face under a point on the top of the cube and select it.
    let probe = DVec2::new(f64::from(W) / 2.0, f64::from(H) * 0.3);
    let hit = pick(
        &scene,
        &camera,
        probe,
        viewport,
        &PickOptions {
            edges: false,
            vertices: false,
            ..Default::default()
        },
    )
    .expect("the cube is under the probe");
    assert!(
        matches!(hit.item, SceneItem::Face { face: 3, .. }),
        "expected the +Y face, got {hit:?}"
    );
    let before = render(&mut renderer, &scene, &camera, &ViewOptions::default());
    scene.selection.selected.insert(hit.item);
    let after = render(&mut renderer, &scene, &camera, &ViewOptions::default());
    let (b, a) = (
        before.pixel(probe.x as u32, probe.y as u32),
        after.pixel(probe.x as u32, probe.y as u32),
    );
    assert!(
        a[2] > a[0] + 40,
        "selected face is not blue: {a:?} (was {b:?})"
    );
    compare("selected_face", &after, reference);
}

#[test]
fn orthographic_wireframe_and_transparency() {
    let Some((mut renderer, reference)) = renderer() else {
        return;
    };
    let (mut scene, mut camera) = cube_scene();
    camera.projection = Projection::Orthographic;
    let id = scene.instances().next().unwrap().0;
    scene.instance_mut(id).unwrap().style.opacity = 0.4;
    let transparent = render(&mut renderer, &scene, &camera, &ViewOptions::default());
    compare("transparent_ortho", &transparent, reference);
    let wire = render(
        &mut renderer,
        &scene,
        &camera,
        &ViewOptions {
            visual_style: c360_render::VisualStyle::Wireframe,
            show_grid: false,
            ..Default::default()
        },
    );
    // Wireframe leaves the centre of a face showing the background.
    assert!(is_background(wire.pixel(W / 2 - 25, H / 2 + 10)));
    compare("wireframe_ortho", &wire, reference);
}

#[test]
fn mirrored_bodies_are_lit_like_their_originals_and_wire_bodies_render() {
    use c360_core_math::{Matrix4, Transform3};
    use c360_render::{BodyStyle, EdgePolyline};

    let Some((mut renderer, _)) = renderer() else {
        return;
    };
    let (mut scene, camera) = cube_scene();
    let options = ViewOptions {
        show_grid: false,
        show_view_cube: false,
        ..Default::default()
    };
    let plain = render(&mut renderer, &scene, &camera, &options);
    // The same cube mirrored through the plane x = 0 occupies the same space.
    let id = scene.instances().next().unwrap().0;
    let mirror = Matrix4::new_nonuniform_scaling(&[-1.0, 1.0, 1.0].into());
    scene.instance_mut(id).unwrap().transform = Transform3::from_matrix_unchecked(mirror);
    // An edge-only body (no triangles) must draw its edges without breaking the frame.
    let wire = MeshData {
        edges: vec![EdgePolyline {
            id: 0,
            points: vec![Point3::new(-15.0, 0.0, 15.0), Point3::new(15.0, 0.0, 15.0)],
        }],
        ..Default::default()
    };
    let wire_mesh = scene.add_mesh(&wire).unwrap();
    scene
        .add_instance(wire_mesh, Transform3::identity(), BodyStyle::default())
        .unwrap();
    let mirrored = render(&mut renderer, &scene, &camera, &options);
    let probe = (W / 2, (f64::from(H) * 0.3) as u32);
    let (a, b) = (
        plain.pixel(probe.0, probe.1),
        mirrored.pixel(probe.0, probe.1),
    );
    assert!(
        a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 6),
        "mirrored top face shaded differently: {a:?} vs {b:?}"
    );
}

#[test]
fn section_plane_shows_the_cut() {
    let Some((mut renderer, _)) = renderer() else {
        return;
    };
    let (mut scene, camera) = cube_scene();
    let before = render(&mut renderer, &scene, &camera, &ViewOptions::default());
    // Cut away the half towards the camera's right (+X); the centre now looks into
    // the cube through the cut.
    scene.section = Some(c360_render::SectionPlane {
        point: c360_render::glam::DVec3::new(0.0, 10.0, 0.0),
        normal: c360_render::glam::DVec3::X,
    });
    let after = render(&mut renderer, &scene, &camera, &ViewOptions::default());
    let (b, a) = (before.pixel(W / 2, H / 2), after.pixel(W / 2, H / 2));
    assert!(
        i32::from(a[0]) > i32::from(a[2]) + 40,
        "the cut is not drawn as a cap: {a:?} (was {b:?})"
    );
    assert!(
        i32::from(b[0]) < i32::from(b[2]) + 20,
        "the uncut cube is grey: {b:?}"
    );
}
