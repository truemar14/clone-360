//! The Bill of Materials window: one row per component, with quantity, material and
//! mass, and Export CSV.

use c360_model::bom::{self, BomRow};
use egui::{RichText, Vec2};

use super::Shell;
use crate::export::MeshFileRequest;
use crate::theme::Palette;

/// The window and the rows it last computed.
#[derive(Debug, Default)]
pub(super) struct BomState {
    pub(super) open: bool,
    /// The document revision `rows` were computed for.
    revision: Option<u64>,
    rows: Vec<BomRow>,
    /// A part number being typed, by component.
    editing: Option<(c360_model::ComponentId, String)>,
}

/// Mass in grams, or kilograms from 1 kg up.
fn mass_text(grams: f64) -> String {
    if grams >= 1000.0 {
        format!("{:.3} kg", grams / 1000.0)
    } else {
        format!("{grams:.2} g")
    }
}

impl Shell {
    /// The bill of materials of the current design (recomputed when the design changes).
    pub fn bill_of_materials(&mut self) -> &[BomRow] {
        if self.bom.revision != Some(self.regen.revision) {
            self.bom.rows = bom::bill_of_materials(&self.document, &self.regen, &self.kernel);
            self.bom.revision = Some(self.regen.revision);
        }
        &self.bom.rows
    }

    /// Write the bill of materials to `path` as CSV.
    pub fn save_bom_csv(&mut self, ctx: &egui::Context, path: &std::path::Path) {
        let path = if path.extension().is_none() {
            path.with_extension("csv")
        } else {
            path.to_path_buf()
        };
        let csv = bom::to_csv(self.bill_of_materials());
        let text = match std::fs::write(&path, csv) {
            Ok(()) => format!("Saved the bill of materials to {}", path.display()),
            Err(e) => format!("Could not write {}: {e}", path.display()),
        };
        self.notify(ctx, text);
    }

    /// Open the Bill of Materials window.
    pub(super) fn open_bom(&mut self) {
        self.bom.open = true;
    }
}

pub(super) fn show(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect) {
    if !shell.bom.open {
        return;
    }
    let palette = Palette::current(ctx);
    let mut open = true;
    let mut export = false;
    let mut part_number = None;
    let mut editing = shell.bom.editing.take();
    let rows = shell.bill_of_materials().to_vec();
    egui::Window::new("Bill of Materials")
        .open(&mut open)
        .default_pos(viewport.left_top() + Vec2::new(40.0, 40.0))
        .resizable(true)
        .show(ctx, |ui| {
            if rows.is_empty() {
                ui.label(
                    RichText::new("The design has no components or bodies yet.")
                        .color(palette.text_weak),
                );
            }
            egui::ScrollArea::vertical()
                .max_height((viewport.height() - 160.0).max(160.0))
                .show(ui, |ui| {
                    egui::Grid::new("bom-grid")
                        .num_columns(7)
                        .striped(true)
                        .spacing([16.0, 4.0])
                        .show(ui, |ui| {
                            for h in [
                                "Item",
                                "Part Number",
                                "Name",
                                "Qty",
                                "Material",
                                "Mass",
                                "Total Mass",
                            ] {
                                ui.label(RichText::new(h).strong());
                            }
                            ui.end_row();
                            for (i, r) in rows.iter().enumerate() {
                                ui.label((i + 1).to_string());
                                let mut text = match &editing {
                                    Some((c, t)) if *c == r.component => t.clone(),
                                    _ => r.part_number.clone(),
                                };
                                let field = ui.add(
                                    egui::TextEdit::singleline(&mut text)
                                        .desired_width(90.0)
                                        .hint_text("—"),
                                );
                                if field.changed() || field.has_focus() {
                                    editing = Some((r.component, text.clone()));
                                }
                                if field.lost_focus() {
                                    editing = None;
                                    if text != r.part_number {
                                        part_number = Some((r.component, text));
                                    }
                                }
                                ui.label(&r.name);
                                ui.label(r.quantity.to_string());
                                ui.label(&r.material);
                                ui.label(mass_text(r.mass));
                                ui.label(mass_text(r.total_mass()));
                                ui.end_row();
                            }
                        });
                });
            let total: f64 = rows.iter().map(BomRow::total_mass).sum();
            let parts: usize = rows.iter().map(|r| r.quantity).sum();
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(format!(
                    "{parts} {}, {}",
                    if parts == 1 { "part" } else { "parts" },
                    mass_text(total)
                ));
                if rows.iter().any(|r| r.failed > 0) {
                    ui.label(
                        RichText::new("Some bodies could not be weighed and are left out.")
                            .small()
                            .color(palette.warning),
                    );
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    export = ui.button("Export CSV…").clicked();
                });
            });
        });
    shell.bom.editing = editing;
    if let Some((component, text)) = part_number {
        shell.edit_document(ctx, |doc| doc.set_part_number(component, text.trim()));
    }
    if export {
        shell.exchange.request = Some(MeshFileRequest::BomCsv {
            file_name: format!("{} BOM.csv", shell.document_name),
        });
    }
    if !open {
        shell.bom.open = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masses_switch_to_kilograms() {
        assert_eq!(mass_text(12.345), "12.35 g");
        assert_eq!(mass_text(2500.0), "2.500 kg");
    }

    #[test]
    fn rows_follow_the_design_and_export_as_csv() {
        let mut shell = Shell::new(super::super::tests::two_component_document(), "Bom");
        let names: Vec<String> = shell
            .bill_of_materials()
            .iter()
            .map(|r| r.name.clone())
            .collect();
        assert_eq!(names, ["Base", "Post"]);
        // Base: 40 × 40 × 10 mm of steel = 125.6 g.
        assert!((shell.bill_of_materials()[0].mass - 125.6).abs() < 1e-6);
        let dir = std::env::temp_dir().join(format!("c360-bom-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("parts");
        shell.save_bom_csv(&egui::Context::default(), &path);
        let csv = std::fs::read_to_string(dir.join("parts.csv")).unwrap();
        assert!(
            csv.contains("\r\n1,,Base,1,Steel,16000.000,125.600,125.600\r\n"),
            "{csv}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
