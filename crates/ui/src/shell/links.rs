//! Linked designs in the shell: Insert into Current Design, noticing that a source file
//! changed, and updating to it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use c360_model::ComponentId;

use super::Shell;
use crate::export::MeshFileRequest;
use crate::link;

/// How often source files are looked at (seconds).
const POLL_SECONDS: f64 = 2.0;

/// What the shell knows about linked source files.
#[derive(Debug, Default)]
pub(super) struct LinkState {
    /// When the files were last looked at (egui time).
    last_poll: Option<f64>,
    /// The modification time last seen for each source path.
    seen: BTreeMap<PathBuf, Option<SystemTime>>,
    /// Linked components whose source has a different version.
    pub(super) outdated: BTreeSet<ComponentId>,
}

impl Shell {
    /// Insert into Current Design: ask the app for a design file.
    pub(super) fn request_insert_design(&mut self) {
        self.cancel_active();
        self.finish_sketch();
        self.exchange.request = Some(MeshFileRequest::InsertDesign);
    }

    /// Insert the design at `path` as a linked component of the active component.
    pub fn insert_design(&mut self, ctx: &egui::Context, path: &Path) {
        let design = match link::read_design(path) {
            Ok(d) => d,
            Err(e) => {
                self.notify(ctx, format!("Could not insert {}: {e}", path.display()));
                return;
            }
        };
        let parent = self.document.active_component();
        let mut inserted = false;
        self.edit_document(ctx, |doc| {
            link::insert(doc, parent, path, &design).map(|_| inserted = true)
        });
        if inserted {
            self.notify(
                ctx,
                format!(
                    "Inserted {} ({} {}) as a linked component",
                    design.name,
                    design.bodies,
                    if design.bodies == 1 { "body" } else { "bodies" }
                ),
            );
        }
    }

    /// Linked components whose source file has changed since they were inserted or last
    /// updated.
    pub fn outdated_links(&self) -> &BTreeSet<ComponentId> {
        &self.links.outdated
    }

    /// Look at linked source files (at most every [`POLL_SECONDS`]) and note the ones that
    /// changed. Called by the app every frame.
    pub fn poll_links(&mut self, ctx: &egui::Context) {
        let linked = link::links(&self.document);
        if linked.is_empty() {
            self.links.outdated.clear();
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(POLL_SECONDS));
        let now = ctx.input(|i| i.time);
        if self.links.last_poll.is_some_and(|t| now - t < POLL_SECONDS) {
            return;
        }
        self.links.last_poll = Some(now);
        let newly = self.refresh_links(false);
        if let Some(name) = newly.first() {
            let text = if newly.len() == 1 {
                format!(
                    "{name} has changed: right-click it and choose Update, or run Update Linked Designs"
                )
            } else {
                format!(
                    "{} linked designs have changed: run Update Linked Designs",
                    newly.len()
                )
            };
            self.notify(ctx, text);
        }
    }

    /// Re-check every linked source (all of them when `force`, else only files whose
    /// modification time changed). Returns the names of components newly out of date.
    pub(super) fn refresh_links(&mut self, force: bool) -> Vec<String> {
        let mut newly = Vec::new();
        let linked = link::links(&self.document);
        self.links
            .outdated
            .retain(|c| linked.iter().any(|(l, _)| l == c));
        for (component, l) in &linked {
            let (component, l) = (*component, l);
            let path = PathBuf::from(&l.path);
            let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
            let changed = self.links.seen.get(&path) != Some(&modified);
            self.links.seen.insert(path.clone(), modified);
            if !force && !changed {
                continue;
            }
            let current = link::version_of(&path).ok();
            let outdated = current.is_some_and(|v| v != l.version);
            if outdated {
                if self.links.outdated.insert(component) {
                    let name = self
                        .document
                        .components()
                        .get(component)
                        .map_or_else(String::new, |c| c.name.clone());
                    newly.push(name);
                }
            } else {
                self.links.outdated.remove(&component);
            }
        }
        self.mark_links();
        newly
    }

    /// Update linked components to their source files: `only` one, or every out-of-date
    /// one. All of them change in one undo step.
    pub fn update_links(&mut self, ctx: &egui::Context, only: Option<ComponentId>) {
        self.refresh_links(true);
        let targets: Vec<ComponentId> = match only {
            Some(c) => vec![c],
            None => self.links.outdated.iter().copied().collect(),
        };
        if targets.is_empty() {
            self.notify(ctx, "Linked designs are up to date");
            return;
        }
        let mut designs = Vec::new();
        for c in &targets {
            let Some(l) = self
                .document
                .components()
                .get(*c)
                .and_then(|d| d.link.clone())
            else {
                continue;
            };
            match link::read_design(Path::new(&l.path)) {
                Ok(d) => designs.push((*c, d)),
                Err(e) => {
                    self.notify(ctx, format!("Could not read {}: {e}", l.path));
                    return;
                }
            }
        }
        let n = designs.len();
        let mut done = false;
        self.edit_document(ctx, |doc| {
            doc.transaction("Update linked designs", |doc| {
                for (c, d) in &designs {
                    link::update(doc, *c, d)?;
                }
                Ok(())
            })
            .map(|()| done = true)
        });
        if done {
            for (c, _) in &designs {
                self.links.outdated.remove(c);
            }
            self.mark_links();
            self.notify(
                ctx,
                format!(
                    "Updated {n} linked {}",
                    if n == 1 { "design" } else { "designs" }
                ),
            );
        }
    }

    /// Mark linked occurrence rows in the browser.
    pub(super) fn mark_links(&mut self) {
        let mut linked = std::collections::BTreeMap::new();
        for c in self.document.components().iter() {
            for o in &c.occurrences {
                if self.is_linked(o.component) {
                    linked.insert(
                        crate::design::occurrence_node(o.id),
                        self.links.outdated.contains(&o.component),
                    );
                }
            }
        }
        self.design.linked = linked;
    }

    /// Whether `component` is linked to another design.
    pub fn is_linked(&self, component: ComponentId) -> bool {
        self.document
            .components()
            .get(component)
            .is_some_and(|c| c.link.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use c360_io::native::{self, NativeFile};

    #[test]
    fn a_changed_source_is_noticed_and_updated() {
        let ctx = egui::Context::default();
        let dir = std::env::temp_dir().join(format!("c360-links-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Part.c360");
        let mut source = crate::shell::tests::box_document();
        native::save(&path, &NativeFile::new(&source)).unwrap();

        let mut shell = Shell::new(c360_model::Document::new(), "Asm");
        shell.insert_design(&ctx, &path);
        assert_eq!(shell.regen.bodies.len(), 1);
        let component = shell.regen.bodies[0].component;
        assert!(shell.is_linked(component));
        assert!(shell.refresh_links(true).is_empty(), "up to date");

        // Change the source: the next check notices it.
        source
            .rename_body(
                c360_model::BodyId {
                    feature: *source.timeline().last().unwrap(),
                    index: 0,
                },
                Some("Plate"),
            )
            .unwrap();
        native::save(&path, &NativeFile::new(&source)).unwrap();
        assert_eq!(shell.refresh_links(true), ["Part"]);
        assert!(shell.outdated_links().contains(&component));
        let revision = shell.document.revision();
        shell.update_links(&ctx, None);
        assert!(shell.outdated_links().is_empty());
        assert_ne!(shell.document.revision(), revision);
        // Nothing left to update.
        shell.update_links(&ctx, None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
