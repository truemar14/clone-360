//! The command system: what toolbar buttons, shortcuts and the command palette run.
//!
//! Every user-visible operation is described by a static [`CommandSpec`] in the
//! [`registry`]. A spec either runs an immediate [`Action`] (undo, open a dialog, toggle a
//! panel) or starts an interactive [`Command`]: a state machine with
//! [`begin`](Command::begin), per-frame [`update`](Command::update) (which draws the
//! command dialog), and [`commit`](Command::commit) or [`cancel`](Command::cancel).
//!
//! Commands edit the [`Document`] through its undoable methods; the shell regenerates
//! and re-projects the [`DesignView`] after every change. Commands without modeling
//! behind them yet are [`DialogCommand`]s, driven by the declarative [`InputSpec`] list
//! in their spec, which say so on OK and change nothing. Extrude and Revolve are
//! [`FeatureCommand`]s: the same dialog, building a real feature with a live preview.

pub mod assemble;
pub mod create;
pub mod dialog;
pub mod feature;
pub mod fuzzy;
pub mod inspect;
pub mod joints;
pub mod keymap;
pub mod material;
pub mod modify;
pub mod registry;

pub use assemble::{ComponentCommand, MoveCommand};
pub use create::{CreateCommand, CreateType};
pub use dialog::DialogCommand;
pub(crate) use feature::plane_ref;
pub use feature::{FeatureCommand, FeatureType};
pub use keymap::Keymap;
pub use modify::{ModifyCommand, ModifyType};

use c360_model::Document;

use crate::design::{DesignView, FeatureKind};
use crate::selection::{Selection, SelectionFilter};
use crate::units::Dimension;

/// Stable command identifier, e.g. `"extrude"`. Used for shortcuts and history.
pub type CommandId = &'static str;

/// Workspaces in the workspace selector. Only `Design` has commands so far.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Workspace {
    /// Parametric modeling.
    #[default]
    Design,
    /// CAM.
    Manufacture,
    /// FEA.
    Simulation,
    /// Rendering.
    Render,
    /// 2D drawings.
    Drawing,
}

impl Workspace {
    /// All workspaces, in selector order.
    pub const ALL: [Self; 5] = [
        Self::Design,
        Self::Manufacture,
        Self::Simulation,
        Self::Render,
        Self::Drawing,
    ];

    /// Upper-case label as shown in the selector.
    pub fn label(self) -> &'static str {
        match self {
            Self::Design => "DESIGN",
            Self::Manufacture => "MANUFACTURE",
            Self::Simulation => "SIMULATION",
            Self::Render => "RENDER",
            Self::Drawing => "DRAWING",
        }
    }

    /// Whether the workspace is implemented.
    pub fn available(self) -> bool {
        self == Self::Design
    }
}

/// Ribbon tabs of the Design workspace.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RibbonTab {
    /// Solid modeling.
    #[default]
    Solid,
    /// Surface modeling.
    Surface,
    /// Mesh editing.
    Mesh,
    /// Sheet metal.
    SheetMetal,
    /// Plastic part design.
    Plastic,
    /// Utilities (3D print, add-ins, preferences).
    Utilities,
    /// Contextual tab shown while a sketch is being edited.
    Sketch,
}

impl RibbonTab {
    /// Tabs that are always shown, in order.
    pub const STANDARD: [Self; 6] = [
        Self::Solid,
        Self::Surface,
        Self::Mesh,
        Self::SheetMetal,
        Self::Plastic,
        Self::Utilities,
    ];

    /// Upper-case label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Solid => "SOLID",
            Self::Surface => "SURFACE",
            Self::Mesh => "MESH",
            Self::SheetMetal => "SHEET METAL",
            Self::Plastic => "PLASTIC",
            Self::Utilities => "UTILITIES",
            Self::Sketch => "SKETCH",
        }
    }
}

/// An immediate operation handled by the shell itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Undo the last commit.
    Undo,
    /// Redo the last undone commit.
    Redo,
    /// Open the command palette (Fusion's "S" shortcut box).
    CommandPalette,
    /// Toggle construction mode for selected sketch entities.
    ToggleConstruction,
    /// Leave the active sketch.
    FinishSketch,
    /// Insert a DXF file into the open sketch.
    InsertDxf,
    /// Save the open sketch as a DXF file.
    SaveSketchDxf,
    /// Open the Parameters dialog.
    Parameters,
    /// Start a new design (asks first if there are unsaved changes).
    New,
    /// Open a design file.
    Open,
    /// Save the design to its file, asking where if it has none.
    Save,
    /// Save the design to a new file.
    SaveAs,
    /// Write bodies to a STEP or mesh file (File › Export).
    Export,
    /// Export bodies for 3D printing (the Export dialog set up for 3MF).
    Print3d,
    /// Add a mesh body from a file.
    InsertMesh,
    /// Add the exact bodies of a STEP file.
    ImportStep,
    /// Open the Preferences dialog.
    Preferences,
    /// Show the keyboard shortcut reference.
    Shortcuts,
    /// Show the About dialog: version, commit, license, GPU, log file.
    About,
    /// Delete the selection.
    Delete,
    /// Play the selected joint's motion until Esc.
    AnimateJoint,
    /// Show the bill of materials.
    BillOfMaterials,
    /// Insert another design file as a linked component.
    InsertDesign,
    /// Update linked components whose source designs changed.
    UpdateLinks,
    /// Open the selection filter menu.
    SelectionFilters,
    /// Return to plain selection: end the running command and explain window selection.
    Select,
    /// Recompute the whole timeline (stub).
    ComputeAll,
    /// Fit the view to the model.
    FitView,
    /// A placeholder for features that are not built yet.
    NotAvailable,
}

/// How a command runs.
#[derive(Debug, Clone, Copy)]
pub enum Behavior {
    /// Run an [`Action`] immediately.
    Action(Action),
    /// Open a command dialog. On commit, add a timeline feature of `feature` kind
    /// (or nothing, for inspection commands).
    Dialog {
        /// Timeline feature created on commit.
        feature: Option<FeatureKind>,
        /// Dialog fields.
        inputs: &'static [InputSpec],
    },
    /// A sketch tool; needs an active sketch.
    Sketch {
        /// Dialog fields.
        inputs: &'static [InputSpec],
    },
}

/// One field in a command dialog.
#[derive(Debug, Clone, Copy)]
pub struct InputSpec {
    /// Field label.
    pub label: &'static str,
    /// Field type and default.
    pub kind: InputKind,
}

/// Field types for command dialogs.
#[derive(Debug, Clone, Copy)]
pub enum InputKind {
    /// Pick entities in the viewport or browser.
    Selection {
        /// What may be picked.
        filter: SelectionFilter,
        /// Minimum number of picks for the command to be valid.
        min: usize,
        /// Maximum number of picks, if limited.
        max: Option<usize>,
    },
    /// A typed value expression with units.
    Value {
        /// Quantity kind.
        dimension: Dimension,
        /// Default expression.
        default: &'static str,
    },
    /// A drop-down.
    Choice {
        /// Options.
        options: &'static [&'static str],
        /// Index of the default option.
        default: usize,
    },
    /// A check box.
    Toggle {
        /// Default state.
        default: bool,
    },
    /// Free text.
    Text {
        /// Default text.
        default: &'static str,
    },
}

/// Static description of a command.
#[derive(Debug, Clone, Copy)]
pub struct CommandSpec {
    /// Stable id.
    pub id: CommandId,
    /// Display name.
    pub name: &'static str,
    /// Icon glyph.
    pub icon: &'static str,
    /// One-line tooltip; empty means "same as name".
    pub tooltip: &'static str,
    /// Ribbon tabs listing the command.
    pub tabs: &'static [RibbonTab],
    /// Ribbon group within those tabs, e.g. "CREATE".
    pub group: &'static str,
    /// Shown as a toolbar button (otherwise only in the group's drop-down).
    pub promoted: bool,
    /// What running it does.
    pub behavior: Behavior,
}

impl CommandSpec {
    /// The `ribbon › group` path shown in the palette, e.g. "Solid › Create".
    pub fn path(&self) -> String {
        let tab = self.tabs.first().map_or("", |t| t.label());
        format!("{} › {}", title_case(tab), title_case(self.group))
    }
}

fn title_case(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(first) => first.to_string() + &c.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Why a command could not commit.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    /// A required selection is missing.
    #[error("{field}: select at least {min}")]
    NeedsSelection {
        /// Field label.
        field: String,
        /// Required count.
        min: usize,
    },
    /// A value field does not evaluate.
    #[error("{field}: {message}")]
    InvalidValue {
        /// Field label.
        field: String,
        /// Evaluation error.
        message: String,
    },
    /// The command needs a state the design is not in.
    #[error("{0}")]
    Unavailable(String),
}

/// What a command may touch while it runs.
#[derive(Debug)]
pub struct CommandContext<'a> {
    /// The last regeneration (solved sketches and their regions, bodies).
    pub regen: &'a c360_model::Regeneration,
    /// The design as last projected (read-only; edits go to `document`).
    pub design: &'a DesignView,
    /// The document; every edit made through it is undoable.
    pub document: &'a mut Document,
    /// The shared selection.
    pub selection: &'a mut Selection,
    /// Message for the status bar after commit.
    pub message: &'a mut Option<String>,
}

/// Something a running command draws over the viewport, in model space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Overlay {
    /// A line between two points (Measure's distance).
    Line(c360_core_math::Point3, c360_core_math::Point3),
    /// A marked point (a closest point, a centre of mass).
    Point(c360_core_math::Point3),
}

/// An interactive command.
///
/// The shell calls `begin` once, then `update` every frame while the command dialog is
/// shown, then exactly one of `commit` (OK / Enter) or `cancel` (Cancel / Esc).
/// A failed `commit` leaves the command running so the user can fix the input.
pub trait Command: std::fmt::Debug {
    /// The spec this command was started from.
    fn spec(&self) -> &'static CommandSpec;

    /// Called once when the command starts.
    fn begin(&mut self, cx: &mut CommandContext<'_>);

    /// Called every frame; draws the dialog body into `ui`.
    fn update(&mut self, ui: &mut egui::Ui, cx: &mut CommandContext<'_>);

    /// Status bar prompt for the current step, e.g. "Select a profile".
    fn hint(&self) -> String;

    /// Whether `commit` would succeed (enables the OK button).
    fn validate(&self, design: &DesignView) -> Result<(), CommandError>;

    /// Apply the command.
    fn commit(&mut self, cx: &mut CommandContext<'_>) -> Result<(), CommandError>;

    /// Abandon the command, undoing any preview state.
    fn cancel(&mut self, cx: &mut CommandContext<'_>);

    /// Whether dragging a selection window over the canvas may add picks. A command
    /// that measures one or two entities turns it off, since a window picks many.
    fn window_selection(&self) -> bool {
        true
    }

    /// The section plane to cut the view with while the command runs (Section
    /// Analysis). The shell keeps the one a committed command shows.
    fn section(&self, _regen: &c360_model::Regeneration) -> Option<SectionDef> {
        None
    }

    /// What to draw over the viewport while the command runs.
    fn overlay(&self) -> Vec<Overlay> {
        Vec::new()
    }
}

/// A section view: a plane, an offset along its normal, and which side is cut away
/// (the side the normal points to, or the other with `flip`).
#[derive(Debug, Clone, PartialEq)]
pub struct SectionDef {
    /// The plane.
    pub plane: c360_model::PlaneRef,
    /// Offset along the plane normal, in mm.
    pub offset: f64,
    /// Cut away the other side.
    pub flip: bool,
}

impl SectionDef {
    /// The cut in model space, if the plane still resolves.
    pub fn resolve(&self, regen: &c360_model::Regeneration) -> Option<c360_render::SectionPlane> {
        let frame = crate::inspect::plane_frame(&self.plane, regen)?;
        let n = frame.z.into_inner() * if self.flip { -1.0 } else { 1.0 };
        let p = frame.origin + frame.z.into_inner() * self.offset;
        Some(c360_render::SectionPlane {
            point: c360_render::glam::DVec3::new(p.x, p.y, p.z),
            normal: c360_render::glam::DVec3::new(n.x, n.y, n.z),
        })
    }
}

/// Start the command for `spec`, or return the action to run instead.
pub fn instantiate(spec: &'static CommandSpec) -> Result<Box<dyn Command>, Action> {
    match spec.behavior {
        Behavior::Action(action) => Err(action),
        Behavior::Dialog { .. } => match (spec.id, FeatureType::for_command(spec.id)) {
            (_, Some(kind)) => Ok(Box::new(FeatureCommand::new(spec, kind))),
            ("measure", None) => Ok(Box::new(inspect::MeasureCommand::new(spec))),
            ("properties" | "center_of_mass", None) => {
                Ok(Box::new(inspect::PropertiesCommand::new(spec)))
            }
            ("section_analysis", None) => Ok(Box::new(inspect::SectionCommand::new(spec))),
            ("move_copy", None) => Ok(Box::new(MoveCommand::new(spec))),
            ("joint" | "as_built_joint", None) => Ok(Box::new(joints::JointCommand::new(spec))),
            ("physical_material", None) => Ok(Box::new(material::MaterialCommand::new(spec))),
            ("drive_joints", None) => Ok(Box::new(joints::DriveCommand::new(spec))),
            ("joint_origin" | "rigid_group" | "motion_link" | "contact_set", None) => Ok(Box::new(
                joints::AssemblyFeatureCommand::for_command(spec).expect("listed above"),
            )),
            ("new_component" | "create_components_from_bodies", None) => Ok(Box::new(
                ComponentCommand::for_command(spec).expect("listed above"),
            )),
            (id, None) => {
                if let Some(kind) = ModifyType::for_command(id) {
                    Ok(Box::new(ModifyCommand::new(spec, kind)))
                } else if let Some(kind) = CreateType::for_command(id) {
                    Ok(Box::new(CreateCommand::new(spec, kind)))
                } else {
                    Ok(Box::new(DialogCommand::new(spec)))
                }
            }
        },
        Behavior::Sketch { .. } => Ok(Box::new(DialogCommand::new(spec))),
    }
}

/// The command that edits feature `id`, prefilled from it, if its type can be edited in
/// a dialog.
pub fn edit_command(
    id: c360_model::FeatureId,
    doc: &c360_model::Document,
    regen: &c360_model::Regeneration,
) -> Option<Box<dyn Command>> {
    use c360_model::FeatureKind as K;
    let kind = &doc.feature(id)?.feature.kind;
    if let K::Joint(_) = kind {
        let spec = registry::find("joint")?;
        return joints::JointCommand::edit(spec, id, doc, regen)
            .map(|c| Box::new(c) as Box<dyn Command>);
    }
    if let Some(command) = CreateType::command_for(kind) {
        let spec = registry::find(command)?;
        return CreateCommand::edit(spec, id, doc, regen).map(|c| Box::new(c) as Box<dyn Command>);
    }
    let command = match kind {
        K::Extrude(_) => "extrude",
        K::Revolve(_) => "revolve",
        K::Fillet(_) => "fillet",
        K::Chamfer(_) => "chamfer",
        K::Shell(_) => "shell",
        K::Draft(_) => "draft",
        K::Thread(_) => "thread",
        other => feature::construction_command(other)?,
    };
    let spec = registry::find(command)?;
    if FeatureType::for_command(command).is_some() {
        FeatureCommand::edit(spec, id, doc, regen).map(|c| Box::new(c) as Box<dyn Command>)
    } else {
        ModifyCommand::edit(spec, id, doc).map(|c| Box::new(c) as Box<dyn Command>)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_title_cased() {
        let extrude = registry::find("extrude").unwrap();
        assert_eq!(extrude.path(), "Solid › Create");
        let flange = registry::find("flange").unwrap();
        assert_eq!(flange.path(), "Sheet Metal › Create");
    }

    #[test]
    fn instantiate_splits_actions_from_commands() {
        assert_eq!(
            instantiate(registry::find("undo").unwrap()).unwrap_err(),
            Action::Undo
        );
        assert_eq!(
            instantiate(registry::find("fillet").unwrap())
                .unwrap()
                .spec()
                .id,
            "fillet"
        );
    }
}
