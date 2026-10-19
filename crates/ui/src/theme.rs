//! Fusion-style light and dark themes.
//!
//! [`Palette`] holds the handful of colours the shell paints by hand (toolbar, panel headers,
//! timeline, accents); [`apply`] derives full egui [`egui::Style`]s from it for both themes
//! and installs the fonts, so switching theme is a single `ctx.set_theme` call.

use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Theme, Vec2};
use serde::{Deserialize, Serialize};

/// The user's theme choice, persisted in preferences.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeChoice {
    /// Light theme (Fusion's default).
    #[default]
    Light,
    /// Dark theme.
    Dark,
    /// Follow the operating system.
    System,
}

impl ThemeChoice {
    /// All choices, in menu order.
    pub const ALL: [Self; 3] = [Self::Light, Self::Dark, Self::System];

    /// Label for menus.
    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::System => "Follow system",
        }
    }

    fn preference(self) -> egui::ThemePreference {
        match self {
            Self::Light => egui::ThemePreference::Light,
            Self::Dark => egui::ThemePreference::Dark,
            Self::System => egui::ThemePreference::System,
        }
    }
}

/// Colours the shell paints directly.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    /// Application bar (very top strip).
    pub app_bar: Color32,
    /// Toolbar and ribbon background.
    pub toolbar: Color32,
    /// Side panel background (browser, comments).
    pub panel: Color32,
    /// Panel header strip ("BROWSER", "COMMENTS").
    pub panel_header: Color32,
    /// Timeline strip background.
    pub timeline: Color32,
    /// Hairline separators and frames.
    pub border: Color32,
    /// Main text.
    pub text: Color32,
    /// Secondary text (group labels, hints).
    pub text_weak: Color32,
    /// Autodesk-style blue used for the active tab, selection and focus.
    pub accent: Color32,
    /// Background of hovered rows and buttons.
    pub hover: Color32,
    /// Background of selected rows.
    pub selected: Color32,
    /// Floating overlays drawn over the viewport (navigation bar, command dialog).
    pub overlay: Color32,
    /// Features after the rollback marker and hidden items.
    pub disabled: Color32,
    /// Warnings in the timeline and dialogs.
    pub warning: Color32,
    /// Errors in the timeline and dialogs.
    pub error: Color32,
}

impl Palette {
    /// Fusion's light theme.
    pub const LIGHT: Self = Self {
        app_bar: Color32::from_rgb(0xE6, 0xE6, 0xE6),
        toolbar: Color32::from_rgb(0xFA, 0xFA, 0xFA),
        panel: Color32::from_rgb(0xF5, 0xF5, 0xF5),
        panel_header: Color32::from_rgb(0xEB, 0xEB, 0xEB),
        timeline: Color32::from_rgb(0xEE, 0xEE, 0xEE),
        border: Color32::from_rgb(0xD4, 0xD4, 0xD4),
        text: Color32::from_rgb(0x3C, 0x3C, 0x3C),
        text_weak: Color32::from_rgb(0x80, 0x80, 0x80),
        accent: Color32::from_rgb(0x06, 0x96, 0xD7),
        hover: Color32::from_rgb(0xE3, 0xF1, 0xF9),
        selected: Color32::from_rgb(0xC7, 0xE5, 0xF5),
        overlay: Color32::from_rgba_premultiplied(0xF8, 0xF8, 0xF8, 0xF0),
        disabled: Color32::from_rgb(0xB0, 0xB0, 0xB0),
        warning: Color32::from_rgb(0xE0, 0x8A, 0x00),
        error: Color32::from_rgb(0xD0, 0x2B, 0x2B),
    };

    /// Fusion's dark theme.
    pub const DARK: Self = Self {
        app_bar: Color32::from_rgb(0x1F, 0x1F, 0x1F),
        toolbar: Color32::from_rgb(0x2E, 0x2E, 0x2E),
        panel: Color32::from_rgb(0x29, 0x29, 0x29),
        panel_header: Color32::from_rgb(0x33, 0x33, 0x33),
        timeline: Color32::from_rgb(0x26, 0x26, 0x26),
        border: Color32::from_rgb(0x45, 0x45, 0x45),
        text: Color32::from_rgb(0xE4, 0xE4, 0xE4),
        text_weak: Color32::from_rgb(0x9A, 0x9A, 0x9A),
        accent: Color32::from_rgb(0x1E, 0xA7, 0xE8),
        hover: Color32::from_rgb(0x3A, 0x3F, 0x44),
        selected: Color32::from_rgb(0x12, 0x4A, 0x68),
        overlay: Color32::from_rgba_premultiplied(0x30, 0x30, 0x30, 0xF0),
        disabled: Color32::from_rgb(0x66, 0x66, 0x66),
        warning: Color32::from_rgb(0xF0, 0xA0, 0x20),
        error: Color32::from_rgb(0xF0, 0x55, 0x55),
    };

    /// The palette for an egui theme.
    pub fn for_theme(theme: Theme) -> &'static Self {
        match theme {
            Theme::Light => &Self::LIGHT,
            Theme::Dark => &Self::DARK,
        }
    }

    /// The palette of the theme currently shown by `ctx`.
    pub fn current(ctx: &egui::Context) -> &'static Self {
        Self::for_theme(ctx.theme())
    }
}

/// Install fonts and both themed styles on `ctx`, then select `choice`.
pub fn apply(ctx: &egui::Context, choice: ThemeChoice) {
    let mut fonts = egui::FontDefinitions::default();
    crate::icons::install(&mut fonts);
    ctx.set_fonts(fonts);
    for theme in [Theme::Light, Theme::Dark] {
        ctx.set_style_of(theme, style_for(theme));
    }
    set_choice(ctx, choice);
}

/// Switch between light, dark and system themes without touching fonts.
pub fn set_choice(ctx: &egui::Context, choice: ThemeChoice) {
    ctx.set_theme(choice.preference());
}

/// Build the egui style for one theme from its [`Palette`].
pub fn style_for(theme: Theme) -> egui::Style {
    let p = Palette::for_theme(theme);
    let mut style = egui::Style {
        visuals: match theme {
            Theme::Light => egui::Visuals::light(),
            Theme::Dark => egui::Visuals::dark(),
        },
        ..Default::default()
    };

    style.text_styles = [
        (
            TextStyle::Small,
            FontId::new(10.5, FontFamily::Proportional),
        ),
        (TextStyle::Body, FontId::new(12.5, FontFamily::Proportional)),
        (
            TextStyle::Button,
            FontId::new(12.5, FontFamily::Proportional),
        ),
        (
            TextStyle::Heading,
            FontId::new(15.0, FontFamily::Proportional),
        ),
        (
            TextStyle::Monospace,
            FontId::new(12.0, FontFamily::Monospace),
        ),
    ]
    .into();

    // CAD chrome is not selectable text; labels must not swallow row clicks.
    style.interaction.selectable_labels = false;

    let s = &mut style.spacing;
    s.item_spacing = Vec2::new(6.0, 4.0);
    s.button_padding = Vec2::new(6.0, 3.0);
    s.interact_size = Vec2::new(36.0, 20.0);
    s.indent = 14.0;
    s.combo_width = 120.0;
    s.text_edit_width = 120.0;

    let v = &mut style.visuals;
    let radius = CornerRadius::same(2);
    v.panel_fill = p.panel;
    v.window_fill = p.overlay;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(4);
    v.menu_corner_radius = radius;
    v.faint_bg_color = p.hover;
    v.extreme_bg_color = match theme {
        Theme::Light => Color32::WHITE,
        Theme::Dark => Color32::from_rgb(0x1C, 0x1C, 0x1C),
    };
    v.selection.bg_fill = p.selected;
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.error;

    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.bg_fill = p.panel;
    for state in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        state.corner_radius = radius;
        state.expansion = 0.0;
    }
    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
    w.inactive.bg_fill = v.extreme_bg_color;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.hovered.weak_bg_fill = p.hover;
    w.hovered.bg_fill = p.hover;
    w.hovered.bg_stroke = Stroke::new(1.0, p.accent.gamma_multiply(0.6));
    w.hovered.fg_stroke = Stroke::new(1.5, p.text);
    w.active.weak_bg_fill = p.selected;
    w.active.bg_fill = p.selected;
    w.active.bg_stroke = Stroke::new(1.0, p.accent);
    w.active.fg_stroke = Stroke::new(1.5, p.text);
    w.open.weak_bg_fill = p.hover;
    w.open.bg_fill = p.hover;
    w.open.bg_stroke = Stroke::new(1.0, p.border);
    w.open.fg_stroke = Stroke::new(1.0, p.text);

    style
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(c: Color32) -> f32 {
        0.2126 * f32::from(c.r()) + 0.7152 * f32::from(c.g()) + 0.0722 * f32::from(c.b())
    }

    #[test]
    fn text_contrasts_with_panels_in_both_themes() {
        for p in [Palette::LIGHT, Palette::DARK] {
            for bg in [p.panel, p.toolbar, p.timeline, p.app_bar] {
                let contrast = (luminance(p.text) - luminance(bg)).abs();
                assert!(contrast > 120.0, "text too close to background: {contrast}");
            }
        }
    }

    #[test]
    fn styles_match_their_theme() {
        assert!(!style_for(Theme::Light).visuals.dark_mode);
        assert!(style_for(Theme::Dark).visuals.dark_mode);
        assert_eq!(
            style_for(Theme::Dark).visuals.panel_fill,
            Palette::DARK.panel
        );
    }

    #[test]
    fn apply_selects_requested_theme() {
        let ctx = egui::Context::default();
        apply(&ctx, ThemeChoice::Dark);
        assert_eq!(ctx.theme(), Theme::Dark);
        set_choice(&ctx, ThemeChoice::Light);
        assert_eq!(ctx.theme(), Theme::Light);
    }
}
