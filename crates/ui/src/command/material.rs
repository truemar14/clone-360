//! Physical Material: assign a library material to bodies and components.

use c360_model::material::LIBRARY;
use c360_model::{BodyId, ComponentId};

use super::{Command, CommandContext, CommandError, CommandSpec, DialogCommand};
use crate::design::{self, DesignView, sentence};
use crate::selection::EntityKind;

/// Field indices of Physical Material.
pub(crate) mod pm {
    pub const OBJECTS: usize = 0;
    pub const MATERIAL: usize = 1;
}

/// Physical Material.
#[derive(Debug)]
pub struct MaterialCommand {
    form: DialogCommand,
}

impl MaterialCommand {
    /// The command for `spec`.
    pub fn new(spec: &'static CommandSpec) -> Self {
        Self {
            form: DialogCommand::new(spec),
        }
    }

    /// The dialog's fields.
    pub fn form_mut(&mut self) -> &mut DialogCommand {
        &mut self.form
    }

    /// The picked bodies and components.
    fn targets(&self, cx: &CommandContext<'_>) -> (Vec<BodyId>, Vec<ComponentId>) {
        let mut bodies = Vec::new();
        let mut components = Vec::new();
        for &e in self.form.picked(pm::OBJECTS) {
            if e.kind == EntityKind::Body
                && let Some(b) = design::node_body(e.id)
                && !bodies.contains(&b)
            {
                bodies.push(b);
            } else if let Some(c) = design::component_occurrence(e)
                .and_then(|o| cx.document.occurrence(o))
                .map(|o| o.component)
                && !components.contains(&c)
            {
                components.push(c);
            }
        }
        (bodies, components)
    }
}

impl Command for MaterialCommand {
    fn spec(&self) -> &'static CommandSpec {
        self.form.spec()
    }

    fn begin(&mut self, cx: &mut CommandContext<'_>) {
        self.form.begin(cx);
    }

    fn update(&mut self, ui: &mut egui::Ui, cx: &mut CommandContext<'_>) {
        self.form.update(ui, cx);
        let m = &LIBRARY[self.form.choice(pm::MATERIAL).min(LIBRARY.len() - 1)];
        ui.weak(format!("Density {} g/cm³", m.density));
    }

    fn hint(&self) -> String {
        self.form.hint()
    }

    fn validate(&self, design: &DesignView) -> Result<(), CommandError> {
        self.form.validate_inputs(design)
    }

    fn commit(&mut self, cx: &mut CommandContext<'_>) -> Result<(), CommandError> {
        self.form.sync_selection(cx);
        self.validate(cx.design)?;
        let name = LIBRARY
            .get(self.form.choice(pm::MATERIAL))
            .ok_or_else(|| CommandError::Unavailable("pick a material".into()))?
            .name;
        let (bodies, components) = self.targets(cx);
        if bodies.is_empty() && components.is_empty() {
            return Err(CommandError::Unavailable(
                "pick bodies or components".into(),
            ));
        }
        let doc = &mut *cx.document;
        let result = doc.transaction("Physical material", |doc| {
            for c in &components {
                doc.set_component_material(*c, Some(name))?;
            }
            for b in &bodies {
                // A body whose component already has this material needs no override.
                let inherits = doc
                    .body_component(*b)
                    .or_else(|| cx.regen.body(*b).map(|x| x.component))
                    .or_else(|| cx.regen.mesh(*b).map(|x| x.component))
                    .and_then(|c| c360_model::material::of_component(doc, c))
                    .is_some_and(|m| m.name == name);
                doc.set_body_material(*b, (!inherits).then_some(name))?;
            }
            Ok(())
        });
        result.map_err(|e| CommandError::Unavailable(sentence(&e.to_string())))?;
        DialogCommand::release_selection(cx);
        let n = bodies.len() + components.len();
        *cx.message = Some(if n == 1 {
            format!("Material set to {name}")
        } else {
            format!("Material set to {name} on {n} items")
        });
        Ok(())
    }

    fn cancel(&mut self, cx: &mut CommandContext<'_>) {
        self.form.cancel(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::registry;
    use crate::selection::{EntityRef, PickMode};
    use crate::shell::Shell;

    fn run(shell: &mut Shell, f: impl FnOnce(&mut CommandContext<'_>)) {
        let regen = shell.regen.clone();
        let design = shell.design.clone();
        let mut message = None;
        let mut cx = CommandContext {
            regen: &regen,
            design: &design,
            document: &mut shell.document,
            selection: &mut shell.selection,
            message: &mut message,
        };
        f(&mut cx);
        shell.sync();
    }

    #[test]
    fn registry_names_match_the_library() {
        let names: Vec<&str> = LIBRARY.iter().map(|m| m.name).collect();
        assert_eq!(registry::MATERIAL_NAMES, names.as_slice());
    }

    #[test]
    fn materials_go_on_components_and_bodies() {
        let mut shell = Shell::new(crate::shell::tests::two_component_document(), "M");
        let occs: Vec<_> = shell
            .document
            .components()
            .get(shell.document.root_component())
            .unwrap()
            .occurrences
            .iter()
            .map(|o| (o.id, o.component))
            .collect();
        let (base, base_c) = occs[0];
        let post_c = occs[1].1;
        let post_body = shell
            .regen
            .bodies
            .iter()
            .find(|b| b.component == post_c)
            .unwrap()
            .id;
        let aluminum = LIBRARY
            .iter()
            .position(|m| m.name == "Aluminum 6061")
            .unwrap();
        let spec = registry::find("physical_material").unwrap();
        let mut cmd = MaterialCommand::new(spec);
        run(&mut shell, |cx| {
            cmd.begin(cx);
            cmd.form_mut().focus(pm::OBJECTS, cx);
        });
        shell
            .selection
            .pick(design::component_ref(base), PickMode::Add);
        shell.selection.pick(
            EntityRef::new(EntityKind::Body, design::body_node(post_body)),
            PickMode::Add,
        );
        run(&mut shell, |cx| {
            cmd.form_mut().sync_selection(cx);
            cmd.form_mut().set_choice(pm::MATERIAL, aluminum);
            cmd.commit(cx).unwrap();
        });
        let doc = &shell.document;
        assert_eq!(
            c360_model::material::of_component(doc, base_c).map(|m| m.name),
            Some("Aluminum 6061")
        );
        assert_eq!(
            c360_model::material::of_body(doc, post_body, post_c).name,
            "Aluminum 6061"
        );
        assert!(c360_model::material::of_component(doc, post_c).is_none());
        // One undo step takes both back.
        shell.document.undo().unwrap();
        assert!(shell.document.data().body_materials.is_empty());
        assert!(c360_model::material::of_component(&shell.document, base_c).is_none());
    }
}
