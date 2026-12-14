//! Keyboard shortcuts, defaulting to Fusion 360's.

use egui::{Key, KeyboardShortcut, Modifiers};

use super::CommandId;

/// Maps key presses to commands.
#[derive(Debug, Clone, PartialEq)]
pub struct Keymap {
    bindings: Vec<(KeyboardShortcut, CommandId)>,
}

const fn key(k: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::NONE, k)
}

const fn shift(k: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::SHIFT, k)
}

const fn cmd(k: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(Modifiers::COMMAND, k)
}

const fn cmd_shift(k: Key) -> KeyboardShortcut {
    KeyboardShortcut::new(
        Modifiers {
            shift: true,
            ..Modifiers::COMMAND
        },
        k,
    )
}

impl Default for Keymap {
    fn default() -> Self {
        Self::fusion()
    }
}

impl Keymap {
    /// Fusion 360's default shortcuts.
    pub fn fusion() -> Self {
        let bindings = vec![
            // Sketch.
            (key(Key::L), "line"),
            (key(Key::R), "rectangle"),
            (key(Key::C), "circle"),
            (key(Key::D), "sketch_dimension"),
            (key(Key::X), "construction_toggle"),
            (key(Key::T), "sketch_trim"),
            (key(Key::O), "sketch_offset"),
            // Model.
            (key(Key::E), "extrude"),
            (key(Key::Q), "press_pull"),
            (key(Key::M), "move_copy"),
            (key(Key::H), "hole"),
            (key(Key::F), "fillet"),
            (key(Key::J), "joint"),
            (shift(Key::J), "as_built_joint"),
            (key(Key::A), "appearance"),
            (key(Key::I), "measure"),
            (key(Key::Delete), "delete"),
            (key(Key::F6), "fit_view"),
            // Shell.
            (key(Key::S), "command_palette"),
            (cmd(Key::Z), "undo"),
            (cmd(Key::Y), "redo"),
            (cmd_shift(Key::Z), "redo"),
            (cmd(Key::S), "save"),
            (cmd_shift(Key::S), "save_as"),
            (cmd(Key::O), "open"),
            (cmd(Key::N), "new_design"),
        ];
        Self { bindings }
    }

    /// The command bound to `key` with exactly `modifiers` held.
    pub fn resolve(&self, modifiers: Modifiers, key: Key) -> Option<CommandId> {
        self.bindings
            .iter()
            .find(|(s, _)| s.logical_key == key && modifiers.matches_exact(s.modifiers))
            .map(|(_, id)| *id)
    }

    /// The first shortcut bound to `command`, for menus and tooltips.
    pub fn shortcut_for(&self, command: &str) -> Option<KeyboardShortcut> {
        self.bindings
            .iter()
            .find(|(_, id)| *id == command)
            .map(|(s, _)| *s)
    }

    /// All bindings, in definition order.
    pub fn bindings(&self) -> &[(KeyboardShortcut, CommandId)] {
        &self.bindings
    }

    /// Consume this frame's key presses that match a binding and return their commands.
    ///
    /// Keys are left alone while a text field has focus, so typing "e" in a dialog never
    /// starts Extrude.
    pub fn take_pressed(&self, ctx: &egui::Context) -> Vec<CommandId> {
        if ctx.text_edit_focused() {
            return Vec::new();
        }
        ctx.input_mut(|input| {
            let mut fired = Vec::new();
            input.events.retain(|event| {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } = event
                    && let Some(id) = self.resolve(*modifiers, *key)
                {
                    fired.push(id);
                    return false;
                }
                true
            });
            fired
        })
    }
}

/// Human-readable form of a shortcut, e.g. "Ctrl+Shift+Z" or "E".
pub fn format_shortcut(shortcut: &KeyboardShortcut) -> String {
    shortcut.format(&egui::ModifierNames::NAMES, cfg!(target_os = "macos"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::registry;

    #[test]
    fn fusion_defaults() {
        let k = Keymap::fusion();
        let none = Modifiers::NONE;
        assert_eq!(k.resolve(none, Key::L), Some("line"));
        assert_eq!(k.resolve(none, Key::R), Some("rectangle"));
        assert_eq!(k.resolve(none, Key::C), Some("circle"));
        assert_eq!(k.resolve(none, Key::E), Some("extrude"));
        assert_eq!(k.resolve(none, Key::Q), Some("press_pull"));
        assert_eq!(k.resolve(none, Key::M), Some("move_copy"));
        assert_eq!(k.resolve(none, Key::H), Some("hole"));
        assert_eq!(k.resolve(none, Key::F), Some("fillet"));
        assert_eq!(k.resolve(none, Key::S), Some("command_palette"));
        assert_eq!(k.resolve(none, Key::D), Some("sketch_dimension"));
        assert_eq!(k.resolve(none, Key::X), Some("construction_toggle"));
        assert_eq!(k.resolve(Modifiers::COMMAND, Key::Z), Some("undo"));
        assert_eq!(k.resolve(Modifiers::COMMAND, Key::Y), Some("redo"));
    }

    #[test]
    fn modifiers_must_match_exactly() {
        let k = Keymap::fusion();
        assert_eq!(
            k.resolve(Modifiers::COMMAND, Key::E),
            None,
            "Ctrl+E is not E"
        );
        assert_eq!(k.resolve(Modifiers::SHIFT, Key::E), None);
        let ctrl_shift = Modifiers {
            shift: true,
            ..Modifiers::COMMAND
        };
        assert_eq!(k.resolve(ctrl_shift, Key::Z), Some("redo"));
        assert_eq!(k.resolve(Modifiers::COMMAND, Key::S), Some("save"));
    }

    #[test]
    fn every_binding_names_a_command() {
        for (_, id) in Keymap::fusion().bindings() {
            assert!(registry::find(id).is_some(), "unknown command {id}");
        }
    }

    #[test]
    fn shortcuts_are_unique() {
        let k = Keymap::fusion();
        for (i, (a, _)) in k.bindings().iter().enumerate() {
            for (b, _) in &k.bindings()[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn take_pressed_consumes_matching_keys() {
        let ctx = egui::Context::default();
        let k = Keymap::fusion();
        let press = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let input = egui::RawInput {
            events: vec![press(Key::E), press(Key::Num1)],
            ..Default::default()
        };
        ctx.begin_pass(input);
        assert_eq!(k.take_pressed(&ctx), ["extrude"]);
        assert_eq!(ctx.input(|i| i.events.len()), 1, "unbound keys stay");
        let mut out = ctx.end_pass();
        out.textures_delta.clear();
    }

    #[test]
    fn formatting() {
        assert_eq!(format_shortcut(&key(Key::E)), "E");
    }
}
