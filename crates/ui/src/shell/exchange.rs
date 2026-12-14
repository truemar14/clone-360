//! The Export dialog (File › Export, 3D Print), the Insert Mesh dialog and the Import
//! STEP dialog.
//!
//! All are small floating windows styled like command dialogs. Export collects format,
//! refinement and unit, then asks the app for a file name ([`MeshFileRequest::Export`]);
//! Insert Mesh and Import STEP ask for a file first ([`MeshFileRequest::Import`],
//! [`MeshFileRequest::ImportStep`]), read it, and then ask how to place it before adding
//! the `Import` feature.

use egui::{RichText, Vec2};

use super::Shell;
use crate::export::{
    self, ExportFormat, ExportSettings, LoadedMesh, LoadedStep, MeshFileRequest, MeshPlacement,
    Refinement, UpAxis,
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
    /// A STEP file read for Import STEP, waiting for its up axis.
    step: Option<(LoadedStep, UpAxis)>,
    pub(super) request: Option<MeshFileRequest>,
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
        self.exchange.step = None;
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

    /// Import STEP: ask the app for a file.
    pub(super) fn request_import_step(&mut self) {
        self.cancel_active();
        self.finish_sketch();
        self.exchange.request = Some(MeshFileRequest::ImportStep);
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
        if settings.format.is_step() {
            let stem = path.file_stem().map_or_else(
                || self.document_name.clone(),
                |s| s.to_string_lossy().into_owned(),
            );
            // A design with components keeps its structure.
            let assembly = self
                .document
                .components()
                .get(self.document.root_component())
                .is_some_and(|r| !r.occurrences.is_empty());
            let result = if assembly {
                export::step_assembly_document(
                    &self.document,
                    &self.regen,
                    bodies,
                    settings.up,
                    &stem,
                    |b| self.body_name(b),
                )
            } else {
                export::step_document(&self.regen, bodies, settings.up, &stem, |b| {
                    self.body_name(b)
                })
            }
            .and_then(|(doc, skipped)| {
                export::write(&path, &doc, settings)
                    .map(|()| (bodies.len().saturating_sub(skipped.len()), skipped))
            });
            let text = match result {
                Ok((n, skipped)) => {
                    let mut text = format!(
                        "Exported {n} {} to {}",
                        if n == 1 { "body" } else { "bodies" },
                        path.display()
                    );
                    if !skipped.is_empty() {
                        text += &format!(
                            ". Skipped {} (mesh bodies cannot be written to STEP)",
                            skipped.join(", ")
                        );
                    }
                    text
                }
                Err(e) => format!("Could not export {}: {e}", path.display()),
            };
            self.notify(ctx, text);
            return;
        }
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

    /// Read the STEP file at `path` and open the Import STEP dialog to place it.
    pub fn begin_import_step(&mut self, ctx: &egui::Context, path: &std::path::Path) {
        match LoadedStep::read(path) {
            Ok(step) => {
                for w in &step.warnings {
                    log::warn!("{}: {w}", path.display());
                }
                self.exchange.step = Some((step, UpAxis::default()));
            }
            Err(e) => self.notify(ctx, format!("Could not read {}: {e}", path.display())),
        }
    }

    /// Add the bodies waiting in the Import STEP dialog to the design.
    pub fn finish_import_step(&mut self, ctx: &egui::Context) {
        let Some((step, up)) = self.exchange.step.take() else {
            return;
        };
        if step.assembly.is_some() {
            let parent = self.document.active_component();
            let result = step.import_as_components(&mut self.document, parent, up);
            self.sync();
            match result {
                Ok(made) => self.notify(
                    ctx,
                    format!(
                        "Imported {} as an assembly of {made} component(s), {} bodies placed",
                        step.source,
                        step.bodies.len()
                    ),
                ),
                Err(e) => self.notify(ctx, format!("Could not import {}: {e}", step.source)),
            }
            self.request_view(super::ViewRequest::FitAll);
            return;
        }
        let data = match step.placed(up) {
            Ok(data) => data,
            Err(e) => {
                self.notify(ctx, format!("Could not import {}: {e}", step.source));
                return;
            }
        };
        let component = self.document.active_component();
        let source = step.source.clone();
        let before = self.document.timeline().len();
        self.edit_document(ctx, |doc| {
            doc.add_feature(c360_model::Feature {
                name: String::new(),
                component,
                kind: c360_model::FeatureKind::Import(c360_model::ImportFeature {
                    source,
                    payload: c360_model::ImportPayload::Step(data),
                }),
            })
            .map(|_| ())
        });
        if self.document.timeline().len() == before {
            return;
        }
        let n = step.bodies.len();
        let mut text = format!(
            "Imported {} ({n} {})",
            step.source,
            if n == 1 { "body" } else { "bodies" }
        );
        if !step.warnings.is_empty() {
            text += &format!(
                "; {} {}, see the log",
                step.warnings.len(),
                if step.warnings.len() == 1 {
                    "warning"
                } else {
                    "warnings"
                }
            );
        }
        self.notify(ctx, text);
        self.request_view(super::ViewRequest::FitAll);
    }

    /// Add the mesh waiting in the Insert Mesh dialog to the design.
    pub fn finish_insert_mesh(&mut self, ctx: &egui::Context) {
        let Some((mesh, placement)) = self.exchange.insert.take() else {
            return;
        };
        let data = mesh.placed(&placement);
        let component = self.document.active_component();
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
    if shell.exchange.step.is_some() {
        step_dialog(shell, ctx, viewport);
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
        if !settings.format.is_step() {
            row(ui, "Refinement", |ui| {
                combo(
                    ui,
                    "export_refinement",
                    &mut settings.refinement,
                    &Refinement::ALL,
                    |r| r.label().to_owned(),
                );
            });
        }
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
                if settings.format.is_step() {
                    step_up_label
                } else {
                    up_label
                },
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

fn step_up_label(axis: UpAxis) -> String {
    match axis {
        UpAxis::Z => "Z up (FreeCAD, Onshape, most CAD)".to_owned(),
        UpAxis::Y => "Y up (as this app)".to_owned(),
    }
}

fn step_dialog(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect) {
    let Some((step, mut up)) = shell.exchange.step.take() else {
        return;
    };
    let answer = dialog_frame(
        ctx,
        viewport,
        icons::DOWNLOAD_SIMPLE,
        "IMPORT STEP",
        |ui, palette| {
            row(ui, "File", |ui| {
                ui.label(RichText::new(&step.source).strong());
            });
            let size = step.size();
            let n = step.bodies.len();
            ui.label(
                RichText::new(format!(
                    "{n} {} · {} × {} × {} mm{}",
                    if n == 1 { "body" } else { "bodies" },
                    short(size[0]),
                    short(size[1]),
                    short(size[2]),
                    match step.declared_unit {
                        Some(u) if u != c360_io::LengthUnit::Millimeter => {
                            format!(" (the file is in {})", u.symbol())
                        }
                        _ => String::new(),
                    }
                ))
                .small()
                .color(palette.text_weak),
            );
            for w in step.warnings.iter().take(3) {
                ui.label(
                    RichText::new(format!("{}  {w}", icons::WARNING))
                        .small()
                        .color(palette.text_weak),
                );
            }
            if step.warnings.len() > 3 {
                ui.label(
                    RichText::new(format!("…and {} more in the log", step.warnings.len() - 3))
                        .small()
                        .color(palette.text_weak),
                );
            }
            ui.add_space(4.0);
            row(ui, "Up Axis", |ui| {
                combo(
                    ui,
                    "step_up",
                    &mut up,
                    &[UpAxis::Z, UpAxis::Y],
                    step_up_label,
                );
            });
            buttons(ui, palette, "OK", true)
        },
    );
    shell.exchange.step = Some((step, up));
    let (ok, cancel) = answer.unwrap_or_default();
    if cancel {
        shell.exchange.step = None;
    } else if ok {
        shell.finish_import_step(ctx);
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
    fn a_step_assembly_imports_as_components() {
        use c360_io::brep::{Occurrence, Product, ProductId};
        let ctx = egui::Context::default();
        let source = Shell::new(box_document(), "Box");
        let solid = source.regen.bodies[0].solid.clone();
        // One part (the box) placed twice in an assembly, 100 mm apart.
        let mut doc =
            c360_io::step::document_from_bodies("Bracket", &[("Bracket", &solid)]).unwrap();
        let part = ProductId(0);
        let top = doc.brep.add_product(Product {
            id: "ASM".into(),
            name: "Frame".into(),
            ..Product::default()
        });
        for (i, x) in [0.0, 100.0].into_iter().enumerate() {
            doc.brep.occurrences.push(Occurrence {
                parent: top,
                child: part,
                placement: c360_core_math::Rigid3::translation(x, 0.0, 0.0),
                name: format!("Bracket:{}", i + 1),
            });
        }
        let path = temp("assembly.step");
        export::write(
            &path,
            &doc,
            &ExportSettings {
                format: ExportFormat::StepAp242,
                ..ExportSettings::default()
            },
        )
        .unwrap();
        let written = export::with_extension(&path, ExportFormat::StepAp242);

        let mut shell = Shell::new(c360_model::Document::new(), "Empty");
        shell.begin_import_step(&ctx, &written);
        std::fs::remove_file(&written).ok();
        let (step, _) = shell.exchange.step.as_ref().expect("dialog open");
        assert!(step.assembly.is_some(), "read as an assembly");
        shell.exchange.step.as_mut().unwrap().1 = UpAxis::Y;
        shell.finish_import_step(&ctx);
        // Frame (the top) holds two occurrences of Bracket; the body is stored once.
        let names: Vec<&str> = shell
            .document
            .components()
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        assert!(
            names.contains(&"Frame") && names.contains(&"Bracket"),
            "{names:?}"
        );
        assert_eq!(shell.regen.bodies.len(), 1);
        let bracket = shell.regen.bodies[0].component;
        let copies: Vec<usize> = shell.regen.instances_of(bracket).map(|(i, _)| i).collect();
        assert_eq!(copies.len(), 2);
        let offset = shell.regen.instance_offset(bracket, copies[1]);
        assert!((offset.translation.vector.x - 100.0).abs() < 1e-9);
        // One undo takes the whole import back.
        shell.document.undo().unwrap();
        shell.sync();
        assert!(shell.regen.bodies.is_empty());
        assert_eq!(shell.document.components().iter().count(), 1);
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
        for format in ExportFormat::ALL.into_iter().filter(|f| !f.is_step()) {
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

    /// The centre of every placed copy of every body, sorted (for comparing layouts).
    fn placed_centres(shell: &Shell) -> Vec<[i64; 3]> {
        let mut out = Vec::new();
        for body in &shell.regen.bodies {
            let b = body.solid.bounding_box();
            let c = c360_core_math::Point3::from((b.min.coords + b.max.coords) * 0.5);
            for (i, _) in shell.regen.instances_of(body.component) {
                let p = shell.regen.instance_offset(body.component, i) * c;
                out.push([p.x, p.y, p.z].map(|v| (v * 1000.0).round() as i64));
            }
        }
        out.sort();
        out
    }

    #[test]
    fn step_export_keeps_components_and_their_placements() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(crate::shell::tests::two_component_document(), "Rig");
        let root = shell.document.root_component();
        let post = shell.document.components().get(root).unwrap().occurrences[1].component;
        shell
            .document
            .add_occurrence(
                root,
                post,
                c360_model::Placement::from_isometry(&c360_core_math::Rigid3::from_parts(
                    c360_core_math::nalgebra::Translation3::new(-50.0, 0.0, 20.0),
                    c360_core_math::nalgebra::UnitQuaternion::from_axis_angle(
                        &c360_core_math::Vector3::y_axis(),
                        0.5,
                    ),
                )),
            )
            .unwrap();
        shell.document.set_part_number(post, "PST-1").unwrap();
        shell.sync();
        let before = placed_centres(&shell);
        assert_eq!(before.len(), 3);
        let path = temp("rig.step");
        shell.export_to(
            &ctx,
            &path,
            &shell.export_bodies(),
            &ExportSettings {
                format: ExportFormat::StepAp242,
                ..ExportSettings::default()
            },
        );
        let written = export::with_extension(&path, ExportFormat::StepAp242);
        let text = std::fs::read_to_string(&written).expect("written");
        assert_eq!(text.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE").count(), 3);
        assert!(text.contains("'PST-1'"));

        let mut back = Shell::new(c360_model::Document::new(), "Empty");
        back.begin_import_step(&ctx, &written);
        std::fs::remove_file(&written).ok();
        assert!(back.exchange.step.as_ref().unwrap().0.assembly.is_some());
        back.finish_import_step(&ctx);
        let names: Vec<&str> = back
            .document
            .components()
            .iter()
            .map(|c| c.name.as_str())
            .collect();
        for n in ["Base", "Post"] {
            assert!(names.contains(&n), "{names:?}");
        }
        // Two bodies, the post's stored once and placed twice, where they were.
        assert_eq!(back.regen.bodies.len(), 2);
        assert_eq!(placed_centres(&back), before);
    }

    #[test]
    fn step_export_and_import_round_trip_exact_bodies() {
        let ctx = egui::Context::default();
        let mut shell = Shell::new(box_document(), "Box");
        let bodies = shell.export_bodies();
        let original = shell.regen.bodies[0].solid.clone();
        let kernel = c360_kernel::RustKernel;
        let volume = |s: &c360_kernel::Solid| {
            c360_kernel::ModelingKernel::mass_properties(
                &kernel,
                s,
                c360_core_math::Tolerance::default(),
            )
            .unwrap()
            .volume
        };
        let v0 = volume(&original);
        for format in [ExportFormat::StepAp242, ExportFormat::StepAp214] {
            let path = temp(&format!("box-{format:?}"));
            shell.export_to(
                &ctx,
                &path,
                &bodies,
                &ExportSettings {
                    format,
                    unit: LengthUnit::In,
                    ..ExportSettings::default()
                },
            );
            let written = export::with_extension(&path, format);
            let text = std::fs::read_to_string(&written).expect("written");
            let schema = if format == ExportFormat::StepAp214 {
                "AUTOMOTIVE_DESIGN"
            } else {
                "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING"
            };
            assert!(text.contains(schema), "{format:?} declares {schema}");
            assert!(text.contains("'INCH'"));

            // Export wrote Z up and Import STEP reads Z up by default: the box comes back
            // where it was, as a second exact body.
            let count = shell.regen.bodies.len();
            shell.begin_import_step(&ctx, &written);
            std::fs::remove_file(&written).ok();
            let (step, up) = shell.exchange.step.as_ref().expect("dialog open");
            assert_eq!(*up, UpAxis::Z);
            assert_eq!(step.bodies.len(), 1);
            shell.finish_import_step(&ctx);
            assert_eq!(shell.regen.bodies.len(), count + 1);
            let imported = &shell.regen.bodies.last().unwrap().solid;
            assert!((volume(imported) - v0).abs() < 1e-9 * v0);
            let (a, b) = (original.bounding_box(), imported.bounding_box());
            assert!((a.min - b.min).norm() < 1e-9 && (a.max - b.max).norm() < 1e-9);
        }

        // The import survives saving: the design keeps the bodies as STEP text.
        let path = temp("box.c360");
        c360_io::native::save(&path, &c360_io::native::NativeFile::new(&shell.document))
            .expect("save");
        let doc = c360_io::native::load(&path).expect("load").into_document();
        std::fs::remove_file(&path).ok();
        let regen = c360_model::regenerate(&doc, &kernel);
        assert_eq!(regen.bodies.len(), shell.regen.bodies.len());
        let reloaded = &regen.bodies.last().unwrap().solid;
        assert!((volume(reloaded) - v0).abs() < 1e-9 * v0);

        // Mesh bodies cannot go to STEP; with nothing else selected that is an error.
        let mut only_mesh = Shell::new(c360_model::Document::new(), "Empty");
        let path = temp("nothing.step");
        only_mesh.export_to(
            &ctx,
            &path,
            &[],
            &ExportSettings {
                format: ExportFormat::StepAp242,
                ..ExportSettings::default()
            },
        );
        assert!(!path.exists());
    }
}
