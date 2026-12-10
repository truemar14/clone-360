//! The About dialog and the notice shown after a crash.

use egui::{RichText, Vec2};

use super::Shell;
use crate::diagnostics::{self, AppInfo, LICENSE, REPOSITORY};
use crate::icons;
use crate::theme::Palette;

/// About dialog state.
#[derive(Debug, Default)]
pub(super) struct AboutState {
    pub(super) info: AppInfo,
    pub(super) open: bool,
    /// Show the "closed unexpectedly" notice for `info.previous_crash`.
    pub(super) crash_notice: bool,
}

pub(super) fn show(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect) {
    if shell.about.open {
        about(shell, ctx, viewport);
    }
    if shell.about.crash_notice {
        crash_notice(shell, ctx, viewport);
    }
}

fn about(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect) {
    let mut open = true;
    let palette = Palette::current(ctx);
    let mut message = None;
    egui::Window::new("About Clone 360")
        .open(&mut open)
        .default_pos(viewport.center() - Vec2::new(220.0, 160.0))
        .resizable(false)
        .collapsible(false)
        .show(ctx, |ui| {
            let info = &shell.about.info;
            ui.horizontal(|ui| {
                ui.label(RichText::new(icons::CUBE).size(40.0).color(palette.accent));
                ui.vertical(|ui| {
                    ui.label(RichText::new(crate::APP_NAME).size(20.0).strong());
                    ui.label(
                        RichText::new("Parametric 3D CAD for Linux, Windows and macOS")
                            .color(palette.text_weak),
                    );
                });
            });
            ui.add_space(8.0);
            egui::Grid::new("about-grid")
                .num_columns(2)
                .spacing([16.0, 4.0])
                .show(ui, |ui| {
                    let row = |ui: &mut egui::Ui, key: &str, value: &str| {
                        ui.label(RichText::new(key).color(palette.text_weak));
                        ui.label(value);
                        ui.end_row();
                    };
                    row(ui, "Version", &info.version);
                    let commit = if info.commit_date.is_empty() {
                        info.commit.clone()
                    } else {
                        format!("{} ({})", info.commit, info.commit_date)
                    };
                    row(ui, "Commit", &commit);
                    if !info.target.is_empty() {
                        row(ui, "Build", &format!("{} {}", info.target, info.profile));
                    }
                    row(ui, "License", LICENSE);
                    row(ui, "System", &diagnostics::os_description());
                    match diagnostics::graphics() {
                        Some(g) => {
                            row(ui, "Windowing", &g.windowing);
                            row(ui, "GPU", &g.adapter_line());
                            row(ui, "Driver", &g.driver);
                        }
                        None => row(ui, "GPU", "unknown"),
                    }
                    let path = |p: &Option<std::path::PathBuf>| {
                        p.as_ref()
                            .map_or_else(|| "none".to_owned(), |p| p.display().to_string())
                    };
                    row(ui, "Log file", &path(&info.log_file));
                    row(ui, "Crash reports", &path(&info.crash_dir));
                });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .button(format!("{}  Copy System Info", icons::CODE))
                    .on_hover_text("Copy version, OS and GPU details for a bug report")
                    .clicked()
                {
                    ui.ctx().copy_text(diagnostics::system_report(info));
                    message = Some("System info copied".to_owned());
                }
                if let Some(log) = &info.log_file
                    && ui
                        .button(format!("{}  Show Log File", icons::FOLDER_OPEN))
                        .clicked()
                {
                    message = reveal(log);
                }
                if ui
                    .button(format!("{}  Report a Problem", icons::WARNING))
                    .on_hover_text("Open a GitHub issue with the system info filled in")
                    .clicked()
                {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab(diagnostics::issue_url(info, false)));
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.hyperlink_to("Source code", REPOSITORY);
                ui.label(RichText::new("·").color(palette.text_weak));
                ui.hyperlink_to("License texts", format!("{REPOSITORY}#license"));
            });
        });
    shell.about.open = open;
    if let Some(m) = message {
        shell.notify(ctx, m);
    }
}

fn crash_notice(shell: &mut Shell, ctx: &egui::Context, viewport: egui::Rect) {
    let Some(report) = shell.about.info.previous_crash.clone() else {
        shell.about.crash_notice = false;
        return;
    };
    let palette = Palette::current(ctx);
    let mut open = true;
    let mut close = false;
    let mut message = None;
    egui::Window::new("Clone 360 Closed Unexpectedly")
        .open(&mut open)
        .default_pos(viewport.center() - Vec2::new(220.0, 80.0))
        .resizable(false)
        .collapsible(false)
        .max_width(440.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(icons::WARNING)
                        .size(28.0)
                        .color(palette.warning),
                );
                ui.add(
                    egui::Label::new(
                        "Clone 360 crashed the last time it ran, and saved a crash report. \
                         Reporting it with the steps that led to the crash helps get it fixed.",
                    )
                    .wrap(),
                );
            });
            ui.add_space(4.0);
            ui.label(RichText::new(report.display().to_string()).monospace());
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui
                    .button(format!("{}  Report on GitHub", icons::WARNING))
                    .clicked()
                {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab(diagnostics::issue_url(
                            &shell.about.info,
                            true,
                        )));
                }
                if ui
                    .button(format!("{}  Show Report", icons::FOLDER_OPEN))
                    .clicked()
                {
                    message = reveal(&report);
                }
                if ui.button("Dismiss").clicked() {
                    close = true;
                }
            });
        });
    if !open || close {
        shell.about.crash_notice = false;
    }
    if let Some(m) = message {
        shell.notify(ctx, m);
    }
}

/// Open the file manager on `path`; returns a status message if that failed.
fn reveal(path: &std::path::Path) -> Option<String> {
    match diagnostics::reveal(path) {
        Ok(()) => None,
        Err(e) => {
            log::warn!("could not open a file manager on {}: {e}", path.display());
            Some(format!("Could not open a file manager: {}", path.display()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::tests::render_headless;
    use crate::theme::ThemeChoice;

    #[test]
    fn about_and_crash_notice_render() {
        for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
            let ctx = egui::Context::default();
            crate::theme::apply(&ctx, choice);
            let mut shell = Shell::default();
            shell.set_app_info(AppInfo {
                commit: "abc1234".into(),
                commit_date: "2026-12-10".into(),
                log_file: Some("/tmp/clone-360.log".into()),
                crash_dir: Some("/tmp/crashes".into()),
                previous_crash: Some("/tmp/crashes/crash.txt".into()),
                ..Default::default()
            });
            assert!(
                shell.about.crash_notice,
                "a previous crash opens the notice"
            );
            shell.run_id(&ctx, "about");
            assert!(shell.about.open);
            render_headless(&mut shell, &ctx, 3);
            assert!(shell.about.open && shell.about.crash_notice);
        }
    }

    #[test]
    fn no_notice_without_a_crash() {
        let mut shell = Shell::default();
        shell.set_app_info(AppInfo::default());
        assert!(!shell.about.crash_notice);
    }
}
