//! The Export dialog (File › Export, 3D Print) and the Insert Mesh dialog.
//!
//! Both are small floating windows styled like command dialogs. Export collects format,
//! refinement and unit, then asks the app for a file name ([`MeshFileRequest::Export`]);
//! Insert Mesh asks for a file first ([`MeshFileRequest::Import`]), reads it, and then
//! asks how to place it before adding the `Import` feature.

use egui::{RichText, Vec2};

use super::Shell;
use crate::export::{
    self, ExportFormat, ExportSettings, LoadedMesh, MeshFileRequest, MeshPlacement, Refinement,
    UpAxis,
};
use crate::icons;
use crate::selection::EntityKind;
use crate::theme::Palette;
use crate::units::LengthUnit;

const WIDTH: f32 = 300.0;

/// Open dialogs and the pending file request.
#[derive(Debug, Default)]
pub(super) struct ExchangeState {
    /// The Export dialog is open; `true` when it was opened as 3D Print.
    export: Option<bool>,
    /// The Export dialog's choices, kept between uses.
    pub(super) settings: ExportSettings,
    /// 3D Print's own choices (it starts from 3MF at high refinement).
    pub(super) print_settings: Option<ExportSettings>,
    /// A mesh read for Insert Mesh, waiting to be placed.
    insert: Option<(LoadedMesh, MeshPlacement)>,
    request: Option<MeshFileRequest>,
}

impl Shell {
    /// Open the Export dialog. 3D Print opens it set up for 3MF at high refinement.
    pub fn open_export(&mut self, ctx: &egui::Context, print: bool) {
        self.cancel_active();
        if self.export_bodies().is_empty() {
            self.notify(ctx, "There are no bodies to export");
            return;
        }
        self.exchange.export = Some(print);
    }

    /// The bodies Export writes: the bodies of the selection (a selected face, edge or
    /// vertex stands for its body), or every visible body when nothing is selected.
    pub fn export_bodies(&self) -> Vec<c360_model::BodyId> {
        let mut picked = Vec::new();
        for e in self.selection.selected() {
            let body = match e.kind {
                EntityKind::Body => crate::design::node_body(e.id),
                EntityKind::Face | EntityKind::Edge | EntityKind::Vertex => {
                    crate::design::topo_of(*e).map(|(b, _)| b)
                }
                _ => None,
            };
            if let Some(b) = body
                && (self.regen.body(b).is_some() || self.regen.mesh(b).is_some())
                && !picked.contains(&b)
            {
                picked.push(b);
            }
        }
        if !picked.is_empty() {
            return picked;
        }
        let visible = |b| self.design.is_visible(crate::design::body_node(b));
        self.regen
            .bodies
            .iter()
            .map(|b| b.id)
            .chain(self.regen.meshes.iter().map(|m| m.id))
            .filter(|b| visible(*b))
            .collect()
    }

    /// A body's name as the browser shows it.
    pub fn body_name(&self, body: c360_model::BodyId) -> String {
        self.design
            .root
            .find(crate::design::body_node(body))
            .map_or_else(|| body.to_string(), |n| n.name.clone())
    }

    /// Close the Export and Insert Mesh dialogs and drop any pending file request
    /// (another design was opened).
    pub(super) fn reset_exchange(&mut self) {
        self.exchange.export = None;
        self.exchange.insert = None;
        self.exchange.request = None;
    }

    /// Take the pending mesh file request; called by the app each frame.
    pub fn take_mesh_file_request(&mut self) -> Option<MeshFileRequest> {
        self.exchange.request.take()
    }

    /// Insert Mesh: ask the app for a file.
    pub(super) fn request_insert_mesh(&mut self) {
        self.cancel_active();
        self.finish_sketch();
        self.exchange.request = Some(MeshFileRequest::Import);
    }

    /// Write `bodies` to `path` (the answer to [`MeshFileRequest::Export`]).
    pub fn export_to(
        &mut self,
        ctx: &egui::Context,
        path: &std::path::Path,
        bodies: &[c360_model::BodyId],
        settings: &ExportSettings,
    ) {
        let path = export::with_extension(path, settings.format);
        let result = export::exchange_document(
            &self.regen,
            self.kernel(),
            bodies,
            settings.refinement,
            settings.up,
            |b| self.body_name(b),
        )
        .and_then(|doc| {
            let triangles: usize = doc.meshes.iter().map(|m| m.triangles.len()).sum();
            export::write(&path, &doc, settings).map(|()| triangles)
        });
        let text = match result {
            Ok(triangles) => format!(
                "Exported {} {} ({triangles} triangles) to {}",
                bodies.len(),
                if bodies.len() == 1 { "body" } else { "bodies" },
                path.display()
            ),
            Err(e) => format!("Could not export {}: {e}", path.display()),
        };
        self.notify(ctx, text);
    }

    /// Read the mesh file at `path` and open the Insert Mesh dialog to place it.
    pub fn begin_insert_mesh(&mut self, ctx: &egui::Context, path: &std::path::Path) {
        match LoadedMesh::read(path) {
            Ok(mesh) => {
                for w in &mesh.warnings {
                    log::warn!("{}: {w}", path.display());
                }
                self.exchange.insert = Some((mesh, MeshPlacement::default()));
            }
            Err(e) => self.notify(ctx, format!("Could not read {}: {e}", path.display())),
        }
    }

    /// Add the mesh waiting in the Insert Mesh dialog to the design.
    pub fn finish_insert_mesh(&mut self, ctx: &egui::Context) {
        let Some((mesh, placement)) = self.exchange.insert.take() else {
            return;
        };
        let data = mesh.placed(&placement);
        let component = self.document.root_component();
        let triangles = data.triangles.len();
        let source = mesh.source.clone();
        let before = self.document.timeline().len();
        self.edit_document(ctx, |doc| {
            doc.add_feature(c360_model::Feature {
                name: String::new(),
                component,
                kind: c360_model::FeatureKind::Import(c360_model::ImportFeature {
                    source,
                    payload: c360_model::ImportPayload::Mesh(data),
                }),
            })
            .map(|_| ())
        });
        if self.document.timeline().len() == before {
            // The edit failed and said why.
            return;
        }
        self.notify(
            ctx,
            format!("Inserted {} ({triangles} triangles)", mesh.source),
        );
        self.request_view(super::ViewRequest::FitAll);
    }
}

pub(super) fn show(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect) {
    if let Some(print) = shell.exchange.export {
        export_dialog(shell, ctx, viewport, print);
    }
    if shell.exchange.insert.is_some() {
        insert_dialog(shell, ctx, viewport);
    }
}

fn dialog_frame<R>(
    ctx: &egui::Context,
    viewport: egui::Rect,
    icon: &str,
    title: &str,
    body: impl FnOnce(&mut egui::Ui, &Palette) -> R,
) -> Option<R> {
    let palette = Palette::current(ctx);
    let title = RichText::new(format!("{icon}  {title}"))
        .strong()
        .size(12.0);
    egui::Window::new(title)
        .id(egui::Id::unique(("exchange_dialog", icon)))
        .default_pos(viewport.right_top() + Vec2::new(-WIDTH - 24.0, 16.0))
        .default_width(WIDTH)
        .collapsible(false)
        .resizable(false)
        .constrain_to(viewport)
        .show(ctx, |ui| {
            ui.set_min_width(WIDTH - 20.0);
            ui.visuals_mut().widgets.inactive.bg_stroke = egui::Stroke::new(1.0, palette.border);
            body(ui, palette)
        })
        .and_then(|r| r.inner)
}

/// OK and Cancel at the bottom right. Returns (ok, cancel).
fn buttons(ui: &mut egui::Ui, palette: &Palette, ok_label: &str, enabled: bool) -> (bool, bool) {
    let (mut ok, mut cancel) = (false, false);
    ui.separator();
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            cancel = ui.button("Cancel").clicked();
            let button = egui::Button::new(RichText::new(ok_label).color(egui::Color32::WHITE))
                .fill(palette.accent)
                .min_size(Vec2::new(60.0, 0.0));
            ok = ui.add_enabled(enabled, button).clicked();
        });
    });
    (ok, cancel)
}

fn row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized([96.0, 18.0], egui::Label::new(label));
        add(ui);
    });
}

fn combo<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut T,
    options: &[T],
    label: impl Fn(T) -> String,
) {
    egui::ComboBox::from_id_salt(id)
        .width(170.0)
        .selected_text(label(*value))
        .show_ui(ui, |ui| {
            for &o in options {
                ui.selectable_value(value, o, label(o));
            }
        });
}

fn export_dialog(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect, print: bool) {
    let bodies = shell.export_bodies();
    let selected = shell.selection.selected().iter().any(|e| {
        matches!(
            e.kind,
            EntityKind::Body | EntityKind::Face | EntityKind::Edge | EntityKind::Vertex
        )
    });
    let (icon, title) = if print {
        (icons::PRINTER, "3D PRINT")
    } else {
        (icons::EXPORT, "EXPORT")
    };
    let mut settings = if print {
        shell
            .exchange
            .print_settings
            .clone()
            .unwrap_or_else(ExportSettings::print)
    } else {
        shell.exchange.settings.clone()
    };
    let answer = dialog_frame(ctx, viewport, icon, title, |ui, palette| {
        let what = match (bodies.len(), selected) {
            (0, _) => "No bodies to export".to_owned(),
            (1, _) => format!("{} (1 body)", shell.body_name(bodies[0])),
            (n, true) => format!("{n} selected bodies"),
            (n, false) => format!("All {n} visible bodies"),
        };
        row(ui, "Bodies", |ui| {
            ui.label(RichText::new(what).strong());
        });
        ui.label(
            RichText::new("Select bodies in the browser or viewport to export only those.")
                .small()
                .color(palette.text_weak),
        );
        ui.add_space(4.0);
        row(ui, "Format", |ui| {
            combo(
                ui,
                "export_format",
                &mut settings.format,
                &ExportFormat::ALL,
                |f| f.label().to_owned(),
            );
        });
        row(ui, "Refinement", |ui| {
            combo(
                ui,
                "export_refinement",
                &mut settings.refinement,
                &Refinement::ALL,
                |r| r.label().to_owned(),
            );
        });
        row(ui, "Unit", |ui| {
            combo(
                ui,
                "export_unit",
                &mut settings.unit,
                &LengthUnit::ALL,
                |u| u.symbol().to_owned(),
            );
        });
        row(ui, "Up Axis", |ui| {
            combo(
                ui,
                "export_up",
                &mut settings.up,
                &[UpAxis::Z, UpAxis::Y],
                up_label,
            );
        });
        buttons(ui, palette, "Export…", !bodies.is_empty())
    });
    if print {
        shell.exchange.print_settings = Some(settings.clone());
    } else {
        shell.exchange.settings = settings.clone();
    }
    let (ok, cancel) = answer.unwrap_or_default();
    if cancel {
        shell.exchange.export = None;
    } else if ok {
        shell.exchange.export = None;
        let stem = match bodies.as_slice() {
            [one] => shell.body_name(*one),
            _ => shell.document_name.clone(),
        };
        let file_name = format!("{}.{}", stem.trim(), settings.format.extension());
        shell.exchange.request = Some(MeshFileRequest::Export {
            bodies,
            settings,
            file_name,
        });
    }
}

fn up_label(axis: UpAxis) -> String {
    match axis {
        UpAxis::Z => "Z up (slicers, most STL files)".to_owned(),
        UpAxis::Y => "Y up".to_owned(),
    }
}

/// A size with up to four decimals and no trailing zeros.
fn short(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn insert_dialog(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect) {
    let Some((mesh, mut placement)) = shell.exchange.insert.take() else {
        return;
    };
    let answer = dialog_frame(
        ctx,
        viewport,
        icons::POLYGON,
        "INSERT MESH",
        |ui, palette| {
            row(ui, "File", |ui| {
                ui.label(RichText::new(&mesh.source).strong());
            });
            let size = mesh.size();
            ui.label(
                RichText::new(format!(
                    "{} triangles · {} × {} × {} {}",
                    mesh.triangles.len(),
                    short(size[0]),
                    short(size[1]),
                    short(size[2]),
                    match mesh.declared_unit {
                        Some(u) => format!("mm (the file is in {})", u.symbol()),
                        None => "in the file's units".to_owned(),
                    }
                ))
                .small()
                .color(palette.text_weak),
            );
            ui.add_space(4.0);
            if mesh.declared_unit.is_none() {
                row(ui, "Unit Type", |ui| {
                    combo(
                        ui,
                        "mesh_unit",
                        &mut placement.unit,
                        &LengthUnit::ALL,
                        |u| u.symbol().to_owned(),
                    );
                });
            }
            row(ui, "Up Axis", |ui| {
                combo(
                    ui,
                    "mesh_up",
                    &mut placement.up,
                    &[UpAxis::Z, UpAxis::Y],
                    up_label,
                );
            });
            row(ui, "", |ui| {
                ui.checkbox(
                    &mut placement.center_on_ground,
                    "Center on the ground plane",
                );
            });
            buttons(ui, palette, "OK", true)
        },
    );
    shell.exchange.insert = Some((mesh, placement));
    let (ok, cancel) = answer.unwrap_or_default();
    if cancel {
        shell.exchange.insert = None;
    } else if ok {
        shell.finish_insert_mesh(ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::{EntityRef, PickMode};
    use crate::shell::tests::{box_document, render_headless};

    fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("c360-exchange-{}-{name}", std::process::id()))
    }

    #[test]
    fn export_writes_every_format_and_insert_mesh_reads_it_back() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(box_document(), "Box");
        let bodies = shell.export_bodies();
        assert_eq!(
            bodies.len(),
            1,
            "all visible bodies when nothing is selected"
        );
        for format in ExportFormat::ALL {
            let path = temp(&format!("box-{:?}", format));
            let settings = ExportSettings {
                format,
                ..ExportSettings::default()
            };
            shell.export_to(&ctx, &path, &bodies, &settings);
            let written = export::with_extension(&path, format);
            let doc = c360_io::import(&written).unwrap_or_else(|e| panic!("{format:?}: {e}"));
            assert_eq!(
                doc.meshes.iter().map(|m| m.triangles.len()).sum::<usize>(),
                12
            );
            // Watertight: every edge is shared by exactly two triangles, once each way.
            let mut edges = std::collections::HashMap::new();
            for t in &doc.meshes[0].triangles {
                for k in 0..3 {
                    *edges.entry((t[k], t[(k + 1) % 3])).or_insert(0) += 1;
                }
            }
            assert!(
                edges
                    .iter()
                    .all(|(&(a, b), &n)| n == 1 && edges.get(&(b, a)) == Some(&1)),
                "{format:?} is not watertight"
            );
            std::fs::remove_file(&written).ok();
        }

        // Insert the STL again, Z-up in centimetres: a second (mesh) body.
        let path = temp("box.stl");
        shell.export_to(
            &ctx,
            &path,
            &bodies,
            &ExportSettings {
                format: ExportFormat::StlBinary,
                unit: LengthUnit::Cm,
                ..ExportSettings::default()
            },
        );
        shell.begin_insert_mesh(&ctx, &path);
        std::fs::remove_file(&path).ok();
        let (mesh, placement) = shell.exchange.insert.as_mut().expect("dialog open");
        assert_eq!(mesh.triangles.len(), 12);
        placement.unit = LengthUnit::Cm;
        // Export wrote Z up by default and Insert Mesh reads Z up by default: the box
        // comes back the way it was.
        assert_eq!(placement.up, UpAxis::Z);
        shell.finish_insert_mesh(&ctx);
        assert_eq!(shell.regen.meshes.len(), 1);
        let inserted = &shell.regen.meshes[0];
        let (min, max) = inserted.mesh.positions.iter().fold(
            ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]),
            |(lo, hi), p| {
                (
                    [lo[0].min(p[0]), lo[1].min(p[1]), lo[2].min(p[2])],
                    [hi[0].max(p[0]), hi[1].max(p[1]), hi[2].max(p[2])],
                )
            },
        );
        let size: Vec<f64> = (0..3).map(|k| max[k] - min[k]).collect();
        for (got, want) in size.iter().zip([40.0, 10.0, 20.0]) {
            assert!((got - want).abs() < 1e-4, "{size:?}");
        }
        let row = shell
            .design
            .root
            .find(crate::design::body_node(inserted.id))
            .expect("a browser row");
        assert_eq!(row.kind, crate::design::NodeKind::MeshBody);
        assert!(row.name.starts_with("c360-exchange"), "{}", row.name);

        // Selecting the mesh body exports only it.
        let mesh_body = inserted.id;
        shell.selection.pick(
            EntityRef::new(EntityKind::Body, crate::design::body_node(mesh_body)),
            PickMode::Replace,
        );
        assert_eq!(shell.export_bodies(), [mesh_body]);

        shell.run_action(&ctx, crate::command::Action::Undo);
        assert!(shell.regen.meshes.is_empty(), "one undo removes it");
    }

    #[test]
    fn the_dialogs_draw_and_request_a_file() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(box_document(), "Box");
        shell.run_id(&ctx, "print_3d");
        assert_eq!(shell.exchange.export, Some(true));
        shell.exchange.settings.format = ExportFormat::Obj;
        render_headless(&mut shell, &ctx, 2);
        assert_eq!(
            shell.exchange.print_settings.as_ref().map(|s| s.format),
            Some(ExportFormat::ThreeMf),
            "3D Print starts from 3MF"
        );
        assert_eq!(
            shell.exchange.settings.format,
            ExportFormat::Obj,
            "and leaves Export's own choice alone"
        );
        shell.replace_document(box_document(), "Other");
        assert_eq!(
            shell.exchange.export, None,
            "a new design closes the dialog"
        );
        shell.run_id(&ctx, "insert_mesh");
        assert_eq!(
            shell.take_mesh_file_request(),
            Some(MeshFileRequest::Import)
        );
        let mut empty = Shell::default();
        empty.run_id(&ctx, "export");
        assert_eq!(empty.exchange.export, None, "nothing to export");
    }
}
