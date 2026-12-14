//! Every command in the Design workspace, laid out like Fusion 360's toolbar.
//!
//! Order matters: within a tab and group, commands appear in the toolbar and drop-down
//! menus in table order.

use super::{Action, Behavior, CommandSpec, InputKind, InputSpec, RibbonTab};
use crate::design::FeatureKind;
use crate::icons as i;
use crate::selection::EntityKind as K;
use crate::selection::SelectionFilter;
use crate::units::Dimension;

use RibbonTab::{Mesh, Plastic, SheetMetal, Sketch, Solid, Surface, Utilities};

const SOLID: &[RibbonTab] = &[Solid];
const SOLID_SURFACE: &[RibbonTab] = &[Solid, Surface];
const SURFACE: &[RibbonTab] = &[Surface];
const MESH: &[RibbonTab] = &[Mesh];
const SHEET: &[RibbonTab] = &[SheetMetal];
const PLASTIC: &[RibbonTab] = &[Plastic];
const UTIL: &[RibbonTab] = &[Utilities];
const SKETCH: &[RibbonTab] = &[Sketch];
/// Groups Fusion repeats on every modeling tab.
const SHARED: &[RibbonTab] = &[Solid, Surface, Mesh, SheetMetal, Plastic];

const fn sel(label: &'static str, kinds: &[K], min: usize, max: Option<usize>) -> InputSpec {
    InputSpec {
        label,
        kind: InputKind::Selection {
            filter: SelectionFilter::of(kinds),
            min,
            max,
        },
    }
}

const fn one(label: &'static str, kinds: &[K]) -> InputSpec {
    sel(label, kinds, 1, Some(1))
}

const fn many(label: &'static str, kinds: &[K]) -> InputSpec {
    sel(label, kinds, 1, None)
}

const fn len(label: &'static str, default: &'static str) -> InputSpec {
    InputSpec {
        label,
        kind: InputKind::Value {
            dimension: Dimension::Length,
            default,
        },
    }
}

const fn ang(label: &'static str, default: &'static str) -> InputSpec {
    InputSpec {
        label,
        kind: InputKind::Value {
            dimension: Dimension::Angle,
            default,
        },
    }
}

const fn num(label: &'static str, default: &'static str) -> InputSpec {
    InputSpec {
        label,
        kind: InputKind::Value {
            dimension: Dimension::Scalar,
            default,
        },
    }
}

const fn choice(
    label: &'static str,
    options: &'static [&'static str],
    default: usize,
) -> InputSpec {
    InputSpec {
        label,
        kind: InputKind::Choice { options, default },
    }
}

const fn toggle(label: &'static str, default: bool) -> InputSpec {
    InputSpec {
        label,
        kind: InputKind::Toggle { default },
    }
}

const fn text(label: &'static str, default: &'static str) -> InputSpec {
    InputSpec {
        label,
        kind: InputKind::Text { default },
    }
}

const PLANE: &[K] = &[K::Construction, K::Face];
/// What a joint origin can be taken from (a joint row picks a Joint Origin feature).
const JOINT_ORIGIN: &[K] = &[K::Face, K::Edge, K::Vertex, K::Joint];
/// Joint motion types, in `c360_model::joint::JointType::ALL` order.
pub(crate) const JOINT_TYPES: &[&str] = &[
    "Rigid",
    "Revolute",
    "Slider",
    "Cylindrical",
    "Pin-slot",
    "Planar",
    "Ball",
];
const AXIS: &[K] = &[K::Edge, K::Construction, K::SketchEntity];
const POINT: &[K] = &[K::Vertex, K::Construction, K::SketchEntity];
const OBJECTS: &[K] = &[K::Body, K::Component, K::Face];
const SKETCH_GEOM: &[K] = &[K::SketchEntity, K::Vertex];
/// What patterns and mirrors copy: bodies, or features picked in the timeline.
const PATTERN_OBJECTS: &[K] = &[K::Body, K::Feature];
/// Pattern directions: origin axes and sketch lines.
const DIRECTION_AXIS: &[K] = &[K::Construction, K::SketchEntity];
/// The operations of features that add or remove material. New Component (index 4)
/// builds a new body and moves the feature into a new component when the command ends.
const FEATURE_OPERATION: InputSpec = choice(
    "Operation",
    &["Join", "Cut", "Intersect", "New Body", "New Component"],
    3,
);
/// Physical materials offered by Physical Material; must match
/// `c360_model::material::LIBRARY` (unit test).
pub const MATERIAL_NAMES: &[&str] = &[
    "Steel",
    "Stainless Steel",
    "Aluminum 6061",
    "Brass",
    "Copper",
    "Titanium",
    "ABS Plastic",
    "PLA Plastic",
    "Nylon 6/6",
    "Polycarbonate",
    "Oak",
    "Water",
];

/// The sizes in [`c360_model::threads::SIZES`], in the same order.
pub const THREAD_SIZES: &[&str] = &[
    "M1.6x0.35",
    "M2x0.4",
    "M2.5x0.45",
    "M3x0.5",
    "M4x0.7",
    "M5x0.8",
    "M6x1",
    "M8x1.25",
    "M8x1",
    "M10x1.5",
    "M10x1.25",
    "M12x1.75",
    "M12x1.5",
    "M12x1.25",
    "M14x2",
    "M16x2",
    "M16x1.5",
    "M20x2.5",
    "M20x1.5",
    "M24x3",
    "M30x3.5",
    "M36x4",
    "#4-40 UNC",
    "#6-32 UNC",
    "#8-32 UNC",
    "#10-24 UNC",
    "#10-32 UNF",
    "1/4-20 UNC",
    "1/4-28 UNF",
    "5/16-18 UNC",
    "5/16-24 UNF",
    "3/8-16 UNC",
    "3/8-24 UNF",
    "1/2-13 UNC",
    "1/2-20 UNF",
];
const OPERATION: InputSpec = choice(
    "Operation",
    &["Join", "Cut", "Intersect", "New Body", "New Component"],
    3,
);
const DIRECTION: InputSpec = choice("Direction", &["One Side", "Two Sides", "Symmetric"], 0);

struct Builder(CommandSpec);

impl Builder {
    const fn promoted(self) -> Self {
        Self(CommandSpec {
            promoted: true,
            ..self.0
        })
    }

    const fn tip(self, tooltip: &'static str) -> Self {
        Self(CommandSpec { tooltip, ..self.0 })
    }
}

const fn spec(
    id: &'static str,
    name: &'static str,
    icon: &'static str,
    tabs: &'static [RibbonTab],
    group: &'static str,
    behavior: Behavior,
) -> Builder {
    Builder(CommandSpec {
        id,
        name,
        icon,
        tooltip: "",
        tabs,
        group,
        promoted: false,
        behavior,
    })
}

const fn feature(kind: FeatureKind, inputs: &'static [InputSpec]) -> Behavior {
    Behavior::Dialog {
        feature: Some(kind),
        inputs,
    }
}

const fn inspect(inputs: &'static [InputSpec]) -> Behavior {
    Behavior::Dialog {
        feature: None,
        inputs,
    }
}

const fn action(a: Action) -> Behavior {
    Behavior::Action(a)
}

const fn sketch(inputs: &'static [InputSpec]) -> Behavior {
    Behavior::Sketch { inputs }
}

use FeatureKind as F;

const COMMANDS: &[Builder] = &[
    // ---------------------------------------------------------------- SOLID › CREATE
    spec(
        "new_component",
        "New Component",
        i::PACKAGE,
        SOLID,
        "CREATE",
        feature(
            F::Component,
            &[
                text("Name", "Component"),
                sel("From Bodies", &[K::Body], 0, None),
                toggle("Activate", true),
            ],
        ),
    )
    .promoted()
    .tip("Creates a component in the active component, empty or from the picked bodies."),
    spec(
        "create_sketch",
        "Create Sketch",
        i::PENCIL_RULER,
        SOLID_SURFACE,
        "CREATE",
        feature(F::Sketch, &[one("Plane", PLANE)]),
    )
    .promoted()
    .tip("Creates a new sketch on a plane or planar face."),
    spec(
        "extrude",
        "Extrude",
        i::ARROW_FAT_UP,
        SOLID_SURFACE,
        "CREATE",
        feature(
            F::Extrude,
            &[
                many("Profile", &[K::SketchProfile]),
                DIRECTION,
                choice("Extent", &["Distance", "To Object", "All"], 0),
                sel(
                    "Object",
                    &[K::Face, K::Construction, K::SketchEntity],
                    0,
                    Some(1),
                ),
                len("Distance", "10 mm"),
                len("Distance 2", "10 mm"),
                ang("Taper Angle", "0 deg"),
                toggle("Flip", false),
                FEATURE_OPERATION,
            ],
        ),
    )
    .promoted()
    .tip("Adds depth to sketch profiles."),
    spec(
        "revolve",
        "Revolve",
        i::ARROW_ARC_RIGHT,
        SOLID_SURFACE,
        "CREATE",
        feature(
            F::Revolve,
            &[
                many("Profile", &[K::SketchProfile]),
                one("Axis", &[K::Construction, K::SketchEntity]),
                choice("Type", &["Full", "Angle", "Symmetric", "Two Sides"], 0),
                ang("Angle", "90 deg"),
                ang("Angle 2", "90 deg"),
                FEATURE_OPERATION,
            ],
        ),
    )
    .promoted()
    .tip("Revolves a profile around an axis."),
    spec(
        "sweep",
        "Sweep",
        i::PATH,
        SOLID_SURFACE,
        "CREATE",
        feature(
            F::Sweep,
            &[
                many("Profile", &[K::SketchProfile]),
                many("Path", &[K::SketchEntity]),
                choice("Orientation", &["Perpendicular", "Parallel"], 0),
                FEATURE_OPERATION,
            ],
        ),
    )
    .tip("Sweeps profiles along a path of sketch curves."),
    spec(
        "loft",
        "Loft",
        i::STACK,
        SOLID_SURFACE,
        "CREATE",
        feature(
            F::Loft,
            &[
                sel("Profiles", &[K::SketchProfile], 2, None),
                FEATURE_OPERATION,
            ],
        ),
    )
    .tip("Blends between two or more profiles, in the order they are picked."),
    spec(
        "rib",
        "Rib",
        i::LINE_SEGMENTS,
        SOLID,
        "CREATE",
        feature(
            F::Other,
            &[
                one("Curve", &[K::SketchEntity]),
                len("Thickness", "2 mm"),
                len("Depth", "10 mm"),
            ],
        ),
    ),
    spec(
        "hole",
        "Hole",
        i::CIRCLE_DASHED,
        SOLID,
        "CREATE",
        feature(
            F::Hole,
            &[
                many("Sketch Points", &[K::SketchEntity]),
                choice("Hole Type", &["Simple", "Counterbore", "Countersink"], 0),
                choice("Hole Tap Type", &["Simple", "Clearance", "Tapped"], 0),
                choice("Size", THREAD_SIZES, 6),
                choice("Extents", &["Distance", "All"], 0),
                len("Diameter", "6 mm"),
                len("Depth", "10 mm"),
                len("Head Diameter", "11 mm"),
                len("Counterbore Depth", "6 mm"),
                ang("Countersink Angle", "90 deg"),
                ang("Drill Point", "118 deg"),
                toggle("Flip", false),
            ],
        ),
    )
    .promoted()
    .tip("Creates simple, counterbore or countersink holes."),
    spec(
        "thread",
        "Thread",
        i::SPIRAL,
        SOLID,
        "CREATE",
        feature(
            F::Thread,
            &[
                many("Faces", &[K::Face]),
                toggle("Modeled", false),
                choice("Size", THREAD_SIZES, 6),
                toggle("Full Length", true),
                len("Length", "10 mm"),
            ],
        ),
    )
    .tip("Records an ISO metric or Unified thread on cylindrical faces."),
    spec(
        "box",
        "Box",
        i::CUBE,
        SOLID_SURFACE,
        "CREATE",
        feature(
            F::Primitive,
            &[
                one("Plane", PLANE),
                len("Length", "20 mm"),
                len("Width", "20 mm"),
                len("Height", "20 mm"),
                OPERATION,
            ],
        ),
    ),
    spec(
        "cylinder",
        "Cylinder",
        i::CYLINDER,
        SOLID_SURFACE,
        "CREATE",
        feature(
            F::Primitive,
            &[
                one("Plane", PLANE),
                len("Diameter", "20 mm"),
                len("Height", "20 mm"),
                OPERATION,
            ],
        ),
    ),
    spec(
        "sphere",
        "Sphere",
        i::GLOBE_SIMPLE,
        SOLID_SURFACE,
        "CREATE",
        feature(
            F::Primitive,
            &[one("Plane", PLANE), len("Diameter", "20 mm"), OPERATION],
        ),
    ),
    spec(
        "torus",
        "Torus",
        i::CIRCLE_HALF,
        SOLID_SURFACE,
        "CREATE",
        feature(
            F::Primitive,
            &[
                one("Plane", PLANE),
                len("Inner Diameter", "20 mm"),
                len("Torus Diameter", "5 mm"),
                OPERATION,
            ],
        ),
    ),
    spec(
        "coil",
        "Coil",
        i::SPIRAL,
        SOLID,
        "CREATE",
        feature(
            F::Primitive,
            &[
                one("Plane", PLANE),
                len("Diameter", "20 mm"),
                num("Revolutions", "5"),
                len("Height", "20 mm"),
                choice(
                    "Section",
                    &[
                        "Circular",
                        "Square",
                        "Triangular (External)",
                        "Triangular (Internal)",
                    ],
                    0,
                ),
                len("Section Size", "2 mm"),
                OPERATION,
            ],
        ),
    ),
    spec(
        "pipe",
        "Pipe",
        i::PATH,
        SOLID,
        "CREATE",
        feature(
            F::Sweep,
            &[
                many("Path", &[K::SketchEntity, K::Edge]),
                choice("Section", &["Circular", "Square", "Triangular"], 0),
                len("Section Size", "5 mm"),
                toggle("Hollow", false),
                OPERATION,
            ],
        ),
    ),
    spec(
        "rectangular_pattern",
        "Rectangular Pattern",
        i::DOTS_NINE,
        SOLID_SURFACE,
        "CREATE",
        feature(
            F::Pattern,
            &[
                many("Objects", PATTERN_OBJECTS),
                one("Direction 1", DIRECTION_AXIS),
                num("Quantity", "3"),
                len("Spacing", "20 mm"),
                toggle("Symmetric", false),
                sel("Direction 2", DIRECTION_AXIS, 0, Some(1)),
                num("Quantity 2", "2"),
                len("Spacing 2", "20 mm"),
            ],
        ),
    )
    .tip("Copies bodies or features in rows and columns. Pick features in the timeline."),
    spec(
        "circular_pattern",
        "Circular Pattern",
        i::DOTS_NINE,
        SOLID_SURFACE,
        "CREATE",
        feature(
            F::Pattern,
            &[
                many("Objects", PATTERN_OBJECTS),
                one("Axis", DIRECTION_AXIS),
                num("Quantity", "6"),
                ang("Total Angle", "360 deg"),
                toggle("Symmetric", false),
            ],
        ),
    )
    .tip("Copies bodies or features around an axis. Pick features in the timeline."),
    spec(
        "mirror",
        "Mirror",
        i::FLIP_HORIZONTAL,
        SOLID_SURFACE,
        "CREATE",
        feature(
            F::Mirror,
            &[
                many("Objects", PATTERN_OBJECTS),
                one("Mirror Plane", &[K::Construction, K::Face]),
            ],
        ),
    )
    .tip("Mirrors bodies or features about a plane. Pick features in the timeline."),
    spec(
        "thicken",
        "Thicken",
        i::STACK,
        SOLID_SURFACE,
        "CREATE",
        feature(
            F::Other,
            &[
                many("Faces", &[K::Face, K::Body]),
                len("Thickness", "1 mm"),
                choice("Direction", &["Side 1", "Side 2", "Symmetric"], 0),
                OPERATION,
            ],
        ),
    ),
    // ---------------------------------------------------------------- SOLID › MODIFY
    spec(
        "press_pull",
        "Press Pull",
        i::ARROWS_OUT_LINE_VERTICAL,
        SOLID_SURFACE,
        "MODIFY",
        feature(
            F::Other,
            &[
                many("Faces/Edges", &[K::Face, K::Edge]),
                len("Distance", "1 mm"),
            ],
        ),
    )
    .promoted()
    .tip("Offsets faces or fillets edges, depending on what is selected."),
    spec(
        "fillet",
        "Fillet",
        i::SQUARE_HALF,
        SOLID_SURFACE,
        "MODIFY",
        feature(
            F::Fillet,
            &[many("Edges", &[K::Edge, K::Face]), len("Radius", "2 mm")],
        ),
    )
    .promoted()
    .tip("Rounds sharp edges."),
    spec(
        "chamfer",
        "Chamfer",
        i::TRIANGLE,
        SOLID_SURFACE,
        "MODIFY",
        feature(
            F::Chamfer,
            &[
                many("Edges", &[K::Edge, K::Face]),
                choice(
                    "Chamfer Type",
                    &["Equal Distance", "Two Distances", "Distance and Angle"],
                    0,
                ),
                len("Distance", "1 mm"),
                len("Distance 2", "1 mm"),
                ang("Angle", "45 deg"),
            ],
        ),
    )
    .promoted()
    .tip("Bevels sharp edges."),
    spec(
        "shell",
        "Shell",
        i::SELECTION_FOREGROUND,
        SOLID,
        "MODIFY",
        feature(
            F::Shell,
            &[
                many("Faces/Body", &[K::Face, K::Body]),
                len("Thickness", "2 mm"),
                choice("Direction", &["Inside", "Outside"], 0),
            ],
        ),
    )
    .promoted()
    .tip("Hollows a body, optionally removing faces."),
    spec(
        "draft",
        "Draft",
        i::ANGLE,
        SOLID,
        "MODIFY",
        feature(
            F::Draft,
            &[
                one("Pull Direction", PLANE),
                many("Faces", &[K::Face]),
                ang("Angle", "1 deg"),
                toggle("Flip", false),
            ],
        ),
    )
    .tip("Tilts faces so the part can be pulled from a mold."),
    spec(
        "scale",
        "Scale",
        i::RESIZE,
        SOLID_SURFACE,
        "MODIFY",
        feature(
            F::Other,
            &[
                many("Entities", &[K::Body, K::Component, K::Sketch]),
                one("Point", POINT),
                choice("Scale Type", &["Uniform", "Non Uniform"], 0),
                num("Scale Factor", "1"),
            ],
        ),
    ),
    spec(
        "combine",
        "Combine",
        i::UNITE,
        SOLID,
        "MODIFY",
        feature(
            F::Combine,
            &[
                one("Target Body", &[K::Body]),
                many("Tool Bodies", &[K::Body]),
                choice("Operation", &["Join", "Cut", "Intersect"], 0),
                toggle("New Component", false),
                toggle("Keep Tools", false),
            ],
        ),
    )
    .promoted()
    .tip("Joins, cuts or intersects bodies."),
    spec(
        "offset_face",
        "Offset Face",
        i::ARROWS_OUT_LINE_VERTICAL,
        SOLID,
        "MODIFY",
        feature(
            F::Other,
            &[many("Faces", &[K::Face]), len("Distance", "1 mm")],
        ),
    ),
    spec(
        "replace_face",
        "Replace Face",
        i::SQUARE_SPLIT_HORIZONTAL,
        SOLID,
        "MODIFY",
        feature(
            F::Other,
            &[
                many("Source Faces", &[K::Face]),
                one("Target Face", &[K::Face, K::Construction]),
            ],
        ),
    ),
    spec(
        "split_face",
        "Split Face",
        i::SCISSORS,
        SOLID_SURFACE,
        "MODIFY",
        feature(
            F::Other,
            &[
                many("Faces to Split", &[K::Face]),
                one(
                    "Splitting Tool",
                    &[K::Construction, K::Face, K::Body, K::SketchEntity],
                ),
            ],
        ),
    ),
    spec(
        "split_body",
        "Split Body",
        i::SCISSORS,
        SOLID_SURFACE,
        "MODIFY",
        feature(
            F::Other,
            &[
                one("Body to Split", &[K::Body]),
                one("Splitting Tool", &[K::Construction, K::Face, K::Body]),
                toggle("Extend Splitting Tool", true),
            ],
        ),
    ),
    spec(
        "move_copy",
        "Move/Copy",
        i::ARROWS_OUT_CARDINAL,
        SOLID_SURFACE,
        "MODIFY",
        feature(
            F::Move,
            &[
                choice("Move Object", &["Bodies", "Components"], 0),
                many("Objects", &[K::Body, K::Component]),
                choice("Move Type", &["Translate", "Rotate"], 0),
                len("X Distance", "0 mm"),
                len("Y Distance", "0 mm"),
                len("Z Distance", "0 mm"),
                sel("Axis", AXIS, 0, Some(1)),
                ang("Angle", "0 deg"),
                toggle("Create Copy", false),
            ],
        ),
    )
    .tip("Moves or copies bodies or components by a distance or about an axis."),
    spec(
        "align",
        "Align",
        i::ALIGN_LEFT,
        SOLID,
        "MODIFY",
        feature(
            F::Move,
            &[
                one("From", &[K::Face, K::Edge, K::Vertex]),
                one("To", &[K::Face, K::Edge, K::Vertex, K::Construction]),
                toggle("Flip", false),
            ],
        ),
    ),
    spec(
        "delete",
        "Delete",
        i::TRASH,
        SOLID_SURFACE,
        "MODIFY",
        action(Action::Delete),
    )
    .tip("Deletes the selected items."),
    spec(
        "physical_material",
        "Physical Material",
        i::DROP,
        SOLID,
        "MODIFY",
        inspect(&[
            many("Objects", &[K::Body, K::Component]),
            choice("Material", MATERIAL_NAMES, 2),
        ]),
    )
    .tip("Sets the engineering material of bodies or components, used for mass and the bill of materials."),
    spec(
        "appearance",
        "Appearance",
        i::PALETTE,
        SOLID_SURFACE,
        "MODIFY",
        inspect(&[
            choice("Apply To", &["Bodies/Components", "Faces"], 0),
            many("Objects", OBJECTS),
            choice(
                "Appearance",
                &[
                    "Steel - Satin",
                    "Aluminum - Anodized Blue",
                    "Plastic - Matte (White)",
                    "Paint - Enamel Glossy (Red)",
                ],
                0,
            ),
        ]),
    ),
    spec(
        "change_parameters",
        "Change Parameters",
        i::FUNCTION,
        SOLID_SURFACE,
        "MODIFY",
        action(Action::Parameters),
    )
    .tip("Opens the Parameters dialog."),
    spec(
        "compute_all",
        "Compute All",
        i::ARROW_CLOCKWISE,
        SOLID,
        "MODIFY",
        action(Action::ComputeAll),
    ),
    // ---------------------------------------------------------------- SOLID › ASSEMBLE
    spec(
        "create_components_from_bodies",
        "Create Components from Bodies",
        i::PACKAGE,
        SOLID,
        "ASSEMBLE",
        feature(F::Component, &[many("Bodies", &[K::Body])]),
    )
    .tip("Turns each picked body into a component of its own."),
    spec(
        "joint",
        "Joint",
        i::LINK,
        SOLID,
        "ASSEMBLE",
        feature(
            F::Joint,
            &[
                one("Component 1", JOINT_ORIGIN),
                one("Component 2", JOINT_ORIGIN),
                choice("Motion Type", JOINT_TYPES, 0),
                ang("Angle", "0 deg"),
                len("Offset Z", "0 mm"),
                toggle("Flip", false),
                text("Minimum", ""),
                text("Maximum", ""),
                text("Rest", ""),
            ],
        ),
    )
    .promoted()
    .tip("Positions components relative to each other and defines motion."),
    spec(
        "as_built_joint",
        "As-built Joint",
        i::LINK_SIMPLE,
        SOLID,
        "ASSEMBLE",
        feature(
            F::Joint,
            &[
                sel("Components", &[K::Component], 2, Some(2)),
                choice("Motion Type", JOINT_TYPES, 0),
                one("Position", JOINT_ORIGIN),
            ],
        ),
    )
    .tip("Joins two components where they are now."),
    spec(
        "joint_origin",
        "Joint Origin",
        i::CROSSHAIR,
        SOLID,
        "ASSEMBLE",
        feature(
            F::Joint,
            &[
                one("Snap", &[K::Vertex, K::Edge, K::Face]),
                ang("Angle", "0 deg"),
                len("Offset Z", "0 mm"),
                toggle("Flip", false),
            ],
        ),
    )
    .tip("A named point and direction on a component for joints to snap to."),
    spec(
        "rigid_group",
        "Rigid Group",
        i::LOCK,
        SOLID,
        "ASSEMBLE",
        feature(
            F::Joint,
            &[
                sel("Components", &[K::Component], 2, None),
                toggle("Include Child Components", true),
            ],
        ),
    )
    .tip("Locks components together so they move as one."),
    spec(
        "drive_joints",
        "Drive Joints",
        i::ENGINE,
        SOLID,
        "ASSEMBLE",
        inspect(&[
            one("Joint", &[K::Joint]),
            ang("Rotation", "0 deg"),
            len("Distance", "0 mm"),
        ]),
    )
    .tip("Sets a joint's angle or distance; the rest of the mechanism follows."),
    spec(
        "motion_link",
        "Motion Link",
        i::LINK_BREAK,
        SOLID,
        "ASSEMBLE",
        feature(
            F::Joint,
            &[
                sel("Joints", &[K::Joint], 2, Some(2)),
                text("First", "360 deg"),
                text("Second", "360 deg"),
                toggle("Reverse", false),
            ],
        ),
    )
    .tip("Couples two joints: gears, rack and pinion, lead screws."),
    spec(
        "animate_joint",
        "Animate Joint",
        i::PLAY,
        SOLID,
        "ASSEMBLE",
        action(Action::AnimateJoint),
    )
    .tip("Plays the selected joint's motion back and forth; Esc stops it."),
    spec(
        "bill_of_materials",
        "Bill of Materials",
        i::TABLE,
        SOLID,
        "ASSEMBLE",
        action(Action::BillOfMaterials),
    )
    .tip("Lists every component with its quantity, material and mass; exports CSV."),
    spec(
        "contact_set",
        "New Contact Set",
        i::STACK,
        SOLID,
        "ASSEMBLE",
        feature(
            F::Joint,
            &[
                sel("Components", &[K::Component], 2, None),
                toggle("Include Child Components", true),
            ],
        ),
    )
    .tip("Stops the picked components from passing through each other when dragged or animated."),
    // ---------------------------------------------------------------- CONSTRUCT
    spec(
        "offset_plane",
        "Offset Plane",
        i::PARALLELOGRAM,
        SHARED,
        "CONSTRUCT",
        feature(
            F::Construction,
            &[one("Plane", PLANE), len("Distance", "10 mm")],
        ),
    )
    .promoted()
    .tip("Creates a construction plane offset from a face or plane."),
    spec(
        "plane_at_angle",
        "Plane at Angle",
        i::PARALLELOGRAM,
        SHARED,
        "CONSTRUCT",
        feature(
            F::Construction,
            &[one("Line", AXIS), ang("Angle", "45 deg")],
        ),
    ),
    spec(
        "tangent_plane",
        "Tangent Plane",
        i::PARALLELOGRAM,
        SHARED,
        "CONSTRUCT",
        feature(
            F::Construction,
            &[one("Face", &[K::Face]), ang("Angle", "0 deg")],
        ),
    ),
    spec(
        "midplane",
        "Midplane",
        i::PARALLELOGRAM,
        SHARED,
        "CONSTRUCT",
        feature(F::Construction, &[sel("Planes", PLANE, 2, Some(2))]),
    ),
    spec(
        "plane_through_three_points",
        "Plane Through Three Points",
        i::PARALLELOGRAM,
        SHARED,
        "CONSTRUCT",
        feature(F::Construction, &[sel("Points", POINT, 3, Some(3))]),
    ),
    spec(
        "axis_through_cylinder",
        "Axis Through Cylinder/Cone/Torus",
        i::LINE_SEGMENT,
        SHARED,
        "CONSTRUCT",
        feature(F::Construction, &[one("Face", &[K::Face])]),
    ),
    spec(
        "axis_through_two_points",
        "Axis Through Two Points",
        i::LINE_SEGMENT,
        SHARED,
        "CONSTRUCT",
        feature(F::Construction, &[sel("Points", POINT, 2, Some(2))]),
    ),
    spec(
        "axis_through_two_planes",
        "Axis Through Two Planes",
        i::LINE_SEGMENT,
        SHARED,
        "CONSTRUCT",
        feature(F::Construction, &[sel("Planes", PLANE, 2, Some(2))]),
    )
    .tip("Creates a construction axis where two planes meet."),
    spec(
        "point_through_three_planes",
        "Point Through Three Planes",
        i::DOT_OUTLINE,
        SHARED,
        "CONSTRUCT",
        feature(F::Construction, &[sel("Planes", PLANE, 3, Some(3))]),
    )
    .tip("Creates a construction point where three planes meet."),
    spec(
        "point_at_edge_and_plane",
        "Point at Edge and Plane",
        i::DOT_OUTLINE,
        SHARED,
        "CONSTRUCT",
        feature(F::Construction, &[one("Edge", AXIS), one("Plane", PLANE)]),
    )
    .tip("Creates a construction point where a line pierces a plane."),
    spec(
        "point_at_vertex",
        "Point at Vertex",
        i::DOT_OUTLINE,
        SHARED,
        "CONSTRUCT",
        feature(F::Construction, &[one("Vertex", &[K::Vertex])]),
    ),
    // ---------------------------------------------------------------- INSPECT
    spec(
        "measure",
        "Measure",
        i::RULER,
        SHARED,
        "INSPECT",
        inspect(&[]),
    )
    .promoted()
    .tip("Measures distances, angles, areas and positions."),
    spec(
        "properties",
        "Properties",
        i::INFO,
        SHARED,
        "INSPECT",
        inspect(&[]),
    )
    .promoted()
    .tip("Shows mass, volume, area, center of mass and inertia of bodies."),
    spec(
        "interference",
        "Interference",
        i::INTERSECT_SQUARE,
        SHARED,
        "INSPECT",
        inspect(&[
            sel("Bodies", &[K::Body, K::Component], 2, None),
            toggle("Include Coincident Faces", false),
        ]),
    ),
    spec(
        "curvature_comb",
        "Curvature Comb Analysis",
        i::WAVE_SINE,
        SHARED,
        "INSPECT",
        inspect(&[
            many("Curves", &[K::Edge, K::SketchEntity]),
            num("Density", "50"),
        ]),
    ),
    spec(
        "zebra_analysis",
        "Zebra Analysis",
        i::BARCODE,
        SHARED,
        "INSPECT",
        inspect(&[
            many("Bodies", &[K::Body, K::Face]),
            choice("Direction", &["Horizontal", "Vertical"], 0),
        ]),
    ),
    spec(
        "draft_analysis",
        "Draft Analysis",
        i::ANGLE,
        SHARED,
        "INSPECT",
        inspect(&[
            many("Bodies", &[K::Body]),
            one("Direction", PLANE),
            ang("Draft Angle", "1 deg"),
        ]),
    ),
    spec(
        "section_analysis",
        "Section Analysis",
        i::SQUARE_SPLIT_HORIZONTAL,
        SHARED,
        "INSPECT",
        inspect(&[
            one("Face", PLANE),
            len("Distance", "0 mm"),
            toggle("Flip", false),
        ]),
    )
    .promoted()
    .tip("Cuts the model with a plane to see inside."),
    spec(
        "center_of_mass",
        "Center of Mass",
        i::TARGET,
        SHARED,
        "INSPECT",
        inspect(&[]),
    )
    .tip("Shows the center of mass and mass properties of bodies."),
    // ---------------------------------------------------------------- INSERT
    spec(
        "insert_derive",
        "Insert Derive",
        i::DOWNLOAD_SIMPLE,
        SHARED,
        "INSERT",
        feature(
            F::Other,
            &[
                choice("Source", &["Gearbox v2", "M6 Bolt", "Housing v7"], 0),
                toggle("Include Parameters", true),
            ],
        ),
    ),
    spec(
        "decal",
        "Decal",
        i::STICKER,
        SHARED,
        "INSERT",
        feature(
            F::Other,
            &[
                one("Face", &[K::Face]),
                choice("Image", &["logo.png", "label.png"], 0),
                num("Opacity", "100"),
            ],
        ),
    ),
    spec(
        "canvas",
        "Canvas",
        i::IMAGE,
        SHARED,
        "INSERT",
        feature(
            F::Other,
            &[
                one("Face", PLANE),
                choice("Image", &["reference-front.jpg", "reference-side.jpg"], 0),
                num("Opacity", "50"),
            ],
        ),
    )
    .promoted()
    .tip("Places a reference image on a plane."),
    spec(
        "insert_mesh",
        "Insert Mesh",
        i::POLYGON,
        SHARED,
        "INSERT",
        action(Action::InsertMesh),
    )
    .tip("Adds a mesh body from an STL, OBJ or 3MF file."),
    spec(
        "insert_design",
        "Insert into Current Design",
        i::LINK,
        SHARED,
        "INSERT",
        action(Action::InsertDesign),
    )
    .tip("Places another design file as a linked component; it can be updated when that file changes."),
    spec(
        "update_links",
        "Update Linked Designs",
        i::ARROW_CLOCKWISE,
        SHARED,
        "INSERT",
        action(Action::UpdateLinks),
    )
    .tip("Brings linked components up to date with their source designs."),
    spec(
        "import_step",
        "Import STEP",
        i::DOWNLOAD_SIMPLE,
        SHARED,
        "INSERT",
        action(Action::ImportStep),
    )
    .tip("Adds the exact bodies of a STEP (AP203, AP214, AP242) file."),
    spec(
        "insert_svg",
        "Insert SVG",
        i::FILE_SVG,
        SHARED,
        "INSERT",
        feature(
            F::Sketch,
            &[
                one("Plane", PLANE),
                choice("File", &["logo.svg"], 0),
                num("Scale", "1"),
            ],
        ),
    ),
    // ---------------------------------------------------------------- SELECT
    spec(
        "select",
        "Select",
        i::CURSOR,
        SHARED,
        "SELECT",
        action(Action::Select),
    )
    .promoted()
    .tip("Selects objects by clicking (the default tool)."),
    spec(
        "window_select",
        "Window Selection",
        i::SELECTION,
        SHARED,
        "SELECT",
        action(Action::Select),
    )
    .tip(
        "Drag in the canvas: left to right selects what is inside, right to left what it touches.",
    ),
    spec(
        "paint_select",
        "Paint Selection",
        i::PAINT_BRUSH,
        SHARED,
        "SELECT",
        action(Action::NotAvailable),
    ),
    spec(
        "selection_filters",
        "Selection Filters",
        i::FUNNEL,
        SHARED,
        "SELECT",
        action(Action::SelectionFilters),
    )
    .tip("Chooses which kinds of objects can be selected."),
    // ---------------------------------------------------------------- SURFACE
    spec(
        "patch",
        "Patch",
        i::SQUARE,
        SURFACE,
        "CREATE",
        feature(
            F::Other,
            &[
                many("Boundary Edges", &[K::Edge, K::SketchEntity]),
                choice("Continuity", &["Connected", "Tangent", "Curvature"], 0),
            ],
        ),
    )
    .promoted()
    .tip("Fills a closed boundary with a surface."),
    spec(
        "ruled",
        "Ruled",
        i::LINE_SEGMENTS,
        SURFACE,
        "CREATE",
        feature(
            F::Other,
            &[
                many("Edges", &[K::Edge, K::SketchEntity]),
                choice("Ruled Type", &["Normal", "Tangent", "Direction"], 0),
                len("Distance", "10 mm"),
            ],
        ),
    ),
    spec(
        "offset_surface",
        "Offset",
        i::STACK,
        SURFACE,
        "CREATE",
        feature(
            F::Other,
            &[many("Faces", &[K::Face]), len("Offset Distance", "1 mm")],
        ),
    ),
    spec(
        "trim",
        "Trim",
        i::SCISSORS,
        SURFACE,
        "MODIFY",
        feature(
            F::Other,
            &[
                one(
                    "Trimming Tool",
                    &[K::Face, K::Body, K::Construction, K::SketchEntity],
                ),
                many("Cells", &[K::Face]),
            ],
        ),
    )
    .promoted(),
    spec(
        "extend",
        "Extend",
        i::ARROWS_HORIZONTAL,
        SURFACE,
        "MODIFY",
        feature(
            F::Other,
            &[
                many("Edges", &[K::Edge]),
                len("Distance", "5 mm"),
                choice("Extend Type", &["Natural", "Tangent", "Perpendicular"], 0),
            ],
        ),
    ),
    spec(
        "stitch",
        "Stitch",
        i::UNITE,
        SURFACE,
        "MODIFY",
        feature(
            F::Other,
            &[
                sel("Surfaces", &[K::Face, K::Body], 2, None),
                len("Tolerance", "0.01 mm"),
            ],
        ),
    )
    .promoted()
    .tip("Joins surfaces into one body; closed results become solids."),
    spec(
        "unstitch",
        "Unstitch",
        i::LINK_BREAK,
        SURFACE,
        "MODIFY",
        feature(F::Other, &[many("Faces/Bodies", &[K::Face, K::Body])]),
    ),
    spec(
        "reverse_normal",
        "Reverse Normal",
        i::ARROW_COUNTER_CLOCKWISE,
        SURFACE,
        "MODIFY",
        feature(F::Other, &[many("Surfaces", &[K::Face, K::Body])]),
    ),
    // ---------------------------------------------------------------- MESH
    spec(
        "tessellate",
        "Tessellate",
        i::POLYGON,
        MESH,
        "CREATE",
        feature(
            F::Other,
            &[
                many("Bodies", &[K::Body]),
                choice("Refinement", &["Coarse", "Medium", "Fine"], 1),
            ],
        ),
    )
    .promoted(),
    spec(
        "mesh_repair",
        "Repair",
        i::WRENCH,
        MESH,
        "PREPARE",
        feature(
            F::Other,
            &[
                one("Body", &[K::Body]),
                choice(
                    "Repair Type",
                    &["Close Holes", "Stitch and Remove", "Wrap", "Rebuild"],
                    0,
                ),
            ],
        ),
    )
    .promoted(),
    spec(
        "face_groups",
        "Generate Face Groups",
        i::SHAPES,
        MESH,
        "PREPARE",
        feature(
            F::Other,
            &[
                one("Body", &[K::Body]),
                choice("Type", &["Fast", "Accurate"], 1),
            ],
        ),
    ),
    spec(
        "remesh",
        "Remesh",
        i::POLYGON,
        MESH,
        "MODIFY",
        feature(
            F::Other,
            &[
                one("Body", &[K::Body]),
                num("Density", "50"),
                toggle("Preserve Sharp Edges", true),
            ],
        ),
    )
    .promoted(),
    spec(
        "reduce",
        "Reduce",
        i::MINUS,
        MESH,
        "MODIFY",
        feature(
            F::Other,
            &[
                one("Body", &[K::Body]),
                choice(
                    "Reduce Target",
                    &["Tolerance", "Proportion", "Face Count"],
                    1,
                ),
                num("Proportion", "50"),
            ],
        ),
    ),
    spec(
        "plane_cut",
        "Plane Cut",
        i::SCISSORS,
        MESH,
        "MODIFY",
        feature(
            F::Other,
            &[
                one("Body", &[K::Body]),
                one("Cutting Plane", PLANE),
                choice("Cut Type", &["Trim", "Split Body", "Split Faces"], 0),
                choice("Fill Type", &["None", "Minimal", "Uniform"], 2),
            ],
        ),
    ),
    spec(
        "smooth_mesh",
        "Smooth",
        i::WAVE_SINE,
        MESH,
        "MODIFY",
        feature(F::Other, &[one("Body", &[K::Body]), num("Smoothing", "20")]),
    ),
    spec(
        "convert_mesh",
        "Convert Mesh",
        i::CUBE,
        MESH,
        "MODIFY",
        feature(
            F::Other,
            &[
                one("Body", &[K::Body]),
                choice("Operation", &["Parametric", "Prismatic", "Faceted"], 1),
            ],
        ),
    )
    .promoted(),
    // ---------------------------------------------------------------- SHEET METAL
    spec(
        "flange",
        "Flange",
        i::ARROW_BEND_UP_RIGHT,
        SHEET,
        "CREATE",
        feature(
            F::Other,
            &[
                many("Edges", &[K::Edge]),
                len("Height", "10 mm"),
                choice(
                    "Bend Position",
                    &["Inside", "Outside", "Adjacent", "Tangent"],
                    0,
                ),
                toggle("Flip", false),
            ],
        ),
    )
    .promoted()
    .tip("Adds a bent wall to an edge."),
    spec(
        "contour_flange",
        "Contour Flange",
        i::PATH,
        SHEET,
        "CREATE",
        feature(
            F::Other,
            &[
                many("Profile", &[K::SketchEntity]),
                len("Distance", "20 mm"),
            ],
        ),
    ),
    spec(
        "bend",
        "Bend",
        i::ARROW_BEND_UP_RIGHT,
        SHEET,
        "CREATE",
        feature(
            F::Other,
            &[
                one("Stationary Side", &[K::Face]),
                one("Bend Line", &[K::SketchEntity]),
                ang("Bend Angle", "90 deg"),
            ],
        ),
    ),
    spec(
        "unfold",
        "Unfold",
        i::ARROWS_OUT,
        SHEET,
        "MODIFY",
        feature(
            F::Other,
            &[
                one("Stationary Entity", &[K::Face]),
                sel("Bends", &[K::Edge, K::Face], 0, None),
            ],
        ),
    )
    .promoted(),
    spec(
        "refold",
        "Refold",
        i::ARROWS_OUT,
        SHEET,
        "MODIFY",
        feature(F::Other, &[one("Stationary Entity", &[K::Face])]),
    ),
    spec(
        "flat_pattern",
        "Create Flat Pattern",
        i::SQUARE,
        SHEET,
        "MODIFY",
        feature(F::Other, &[one("Stationary Face", &[K::Face])]),
    )
    .promoted(),
    spec(
        "sheet_metal_rules",
        "Sheet Metal Rules",
        i::SLIDERS_HORIZONTAL,
        SHEET,
        "MODIFY",
        inspect(&[
            choice("Rule", &["Steel (mm)", "Aluminum (mm)", "Copper (mm)"], 0),
            len("Thickness", "1.5 mm"),
            len("Bend Radius", "1.5 mm"),
            num("K Factor", "0.44"),
        ]),
    ),
    // ---------------------------------------------------------------- PLASTIC
    spec(
        "boss",
        "Boss",
        i::CYLINDER,
        PLASTIC,
        "CREATE",
        feature(
            F::Other,
            &[
                many("Position", POINT),
                len("Diameter", "6 mm"),
                len("Height", "8 mm"),
                ang("Draft", "1 deg"),
            ],
        ),
    )
    .promoted(),
    spec(
        "snap_fit",
        "Snap Fit",
        i::LINK_SIMPLE,
        PLASTIC,
        "CREATE",
        feature(
            F::Other,
            &[
                one("Position", POINT),
                choice("Type", &["Hook", "Groove"], 0),
                len("Length", "8 mm"),
            ],
        ),
    )
    .promoted(),
    spec(
        "lip_groove",
        "Lip/Groove",
        i::SQUARE_HALF,
        PLASTIC,
        "CREATE",
        feature(
            F::Other,
            &[
                many("Edges", &[K::Edge]),
                choice("Type", &["Lip", "Groove"], 0),
                len("Height", "1 mm"),
            ],
        ),
    ),
    spec(
        "plastic_rules",
        "Plastic Rules",
        i::SLIDERS_HORIZONTAL,
        PLASTIC,
        "MODIFY",
        inspect(&[
            choice("Material", &["ABS", "PC", "PP", "Nylon 6"], 0),
            len("Nominal Wall", "2 mm"),
            ang("Draft", "1 deg"),
        ]),
    )
    .promoted(),
    // ---------------------------------------------------------------- UTILITIES
    spec(
        "print_3d",
        "3D Print",
        i::PRINTER,
        UTIL,
        "MAKE",
        action(Action::Print3d),
    )
    .promoted()
    .tip("Exports bodies for 3D printing."),
    spec(
        "scripts_addins",
        "Scripts and Add-Ins",
        i::CODE,
        UTIL,
        "ADD-INS",
        action(Action::NotAvailable),
    )
    .promoted(),
    spec(
        "parameters",
        "Parameters",
        i::FUNCTION,
        UTIL,
        "UTILITY",
        action(Action::Parameters),
    ),
    spec(
        "preferences",
        "Preferences",
        i::GEAR,
        UTIL,
        "UTILITY",
        action(Action::Preferences),
    )
    .promoted(),
    spec(
        "shortcuts",
        "Keyboard Shortcuts",
        i::KEYBOARD,
        UTIL,
        "UTILITY",
        action(Action::Shortcuts),
    ),
    spec(
        "about",
        "About Clone 360",
        i::INFO,
        UTIL,
        "UTILITY",
        action(Action::About),
    ),
    // ---------------------------------------------------------------- SKETCH (contextual)
    spec(
        "line",
        "Line",
        i::LINE_SEGMENT,
        SKETCH,
        "CREATE",
        sketch(&[len("Length", "20 mm"), ang("Angle", "0 deg")]),
    )
    .promoted()
    .tip("Draws lines and tangent arcs."),
    spec(
        "rectangle",
        "2-Point Rectangle",
        i::RECTANGLE,
        SKETCH,
        "CREATE",
        sketch(&[
            choice("Type", &["2-Point", "3-Point", "Center"], 0),
            len("Width", "20 mm"),
            len("Height", "10 mm"),
        ]),
    )
    .promoted(),
    spec(
        "circle",
        "Center Diameter Circle",
        i::CIRCLE,
        SKETCH,
        "CREATE",
        sketch(&[
            choice(
                "Type",
                &[
                    "Center Diameter",
                    "2-Point",
                    "3-Point",
                    "2-Tangent",
                    "3-Tangent",
                ],
                0,
            ),
            len("Diameter", "20 mm"),
        ]),
    )
    .promoted(),
    spec(
        "arc",
        "3-Point Arc",
        i::CIRCLE_HALF,
        SKETCH,
        "CREATE",
        sketch(&[
            choice("Type", &["3-Point", "Center Point", "Tangent"], 0),
            len("Radius", "10 mm"),
            ang("Sweep", "90 deg"),
        ]),
    )
    .promoted(),
    spec(
        "polygon",
        "Circumscribed Polygon",
        i::HEXAGON,
        SKETCH,
        "CREATE",
        sketch(&[
            choice("Type", &["Circumscribed", "Inscribed", "Edge"], 0),
            num("Sides", "6"),
            len("Diameter", "20 mm"),
        ]),
    )
    .promoted(),
    spec(
        "spline",
        "Control Point Spline",
        i::BEZIER_CURVE,
        SKETCH,
        "CREATE",
        sketch(&[]),
    )
    .tip("Draws a spline through control points; Enter or double-click finishes it."),
    spec(
        "slot",
        "Center to Center Slot",
        i::RECTANGLE,
        SKETCH,
        "CREATE",
        sketch(&[
            choice(
                "Type",
                &[
                    "Center to Center",
                    "Overall",
                    "Center Point",
                    "Three Point Arc",
                ],
                0,
            ),
            len("Width", "5 mm"),
        ]),
    ),
    spec(
        "sketch_point",
        "Point",
        i::DOT,
        SKETCH,
        "CREATE",
        sketch(&[]),
    ),
    spec(
        "sketch_project",
        "Project",
        i::SELECTION_FOREGROUND,
        SKETCH,
        "CREATE",
        sketch(&[]),
    )
    .tip("Projects body edges and faces onto the sketch plane; they follow the model."),
    spec(
        "sketch_text",
        "Text",
        i::TEXT_T,
        SKETCH,
        "CREATE",
        sketch(&[text("Text", "Clone 360"), len("Height", "5 mm")]),
    ),
    spec(
        "sketch_mirror",
        "Mirror",
        i::FLIP_HORIZONTAL,
        SKETCH,
        "CREATE",
        sketch(&[
            many("Objects", &[K::SketchEntity]),
            one("Mirror Line", &[K::SketchEntity]),
        ]),
    ),
    spec(
        "sketch_rectangular_pattern",
        "Rectangular Pattern",
        i::GRID_FOUR,
        SKETCH,
        "CREATE",
        sketch(&[]),
    )
    .tip("Copies sketch geometry on a grid."),
    spec(
        "sketch_circular_pattern",
        "Circular Pattern",
        i::CIRCLE_DASHED,
        SKETCH,
        "CREATE",
        sketch(&[]),
    )
    .tip("Copies sketch geometry around a centre point."),
    spec(
        "sketch_dimension",
        "Sketch Dimension",
        i::ARROWS_HORIZONTAL,
        SKETCH,
        "CREATE",
        sketch(&[
            sel("Entities", SKETCH_GEOM, 1, Some(2)),
            len("Value", "10 mm"),
        ]),
    )
    .promoted()
    .tip("Dimensions sketch geometry."),
    spec(
        "sketch_fillet",
        "Fillet",
        i::SQUARE_HALF,
        SKETCH,
        "MODIFY",
        sketch(&[
            sel("Curves", &[K::SketchEntity], 2, Some(2)),
            len("Radius", "1 mm"),
        ]),
    )
    .promoted(),
    spec(
        "sketch_chamfer",
        "Chamfer",
        i::TRIANGLE,
        SKETCH,
        "MODIFY",
        sketch(&[]),
    )
    .tip("Cuts the corner between two lines."),
    spec(
        "sketch_trim",
        "Trim",
        i::SCISSORS,
        SKETCH,
        "MODIFY",
        sketch(&[many("Curves", &[K::SketchEntity])]),
    )
    .promoted(),
    spec(
        "sketch_extend",
        "Extend",
        i::ARROWS_HORIZONTAL,
        SKETCH,
        "MODIFY",
        sketch(&[many("Curves", &[K::SketchEntity])]),
    ),
    spec(
        "sketch_break",
        "Break",
        i::LINK_BREAK,
        SKETCH,
        "MODIFY",
        sketch(&[]),
    )
    .tip("Splits a curve where other curves cross it."),
    spec(
        "sketch_offset",
        "Offset",
        i::STACK,
        SKETCH,
        "MODIFY",
        sketch(&[
            many("Curves", &[K::SketchEntity]),
            len("Offset Position", "1 mm"),
        ]),
    )
    .promoted(),
    spec(
        "construction_toggle",
        "Normal/Construction",
        i::LINE_SEGMENTS,
        SKETCH,
        "MODIFY",
        action(Action::ToggleConstruction),
    )
    .tip("Toggles selected sketch geometry between normal and construction."),
    spec(
        "constraint_coincident",
        "Coincident",
        i::DOT,
        SKETCH,
        "CONSTRAINTS",
        sketch(&[sel("Entities", SKETCH_GEOM, 2, Some(2))]),
    )
    .promoted(),
    spec(
        "constraint_horizontal_vertical",
        "Horizontal/Vertical",
        i::ARROWS_OUT_CARDINAL,
        SKETCH,
        "CONSTRAINTS",
        sketch(&[sel("Entities", SKETCH_GEOM, 1, Some(2))]),
    )
    .promoted()
    .tip("Makes a line, or two points, horizontal or vertical."),
    spec(
        "constraint_collinear",
        "Collinear",
        i::LINE_SEGMENTS,
        SKETCH,
        "CONSTRAINTS",
        sketch(&[sel("Lines", &[K::SketchEntity], 2, Some(2))]),
    ),
    spec(
        "constraint_concentric",
        "Concentric",
        i::TARGET,
        SKETCH,
        "CONSTRAINTS",
        sketch(&[sel("Curves", &[K::SketchEntity], 2, Some(2))]),
    ),
    spec(
        "constraint_midpoint",
        "Midpoint",
        i::TRIANGLE,
        SKETCH,
        "CONSTRAINTS",
        sketch(&[sel("Entities", SKETCH_GEOM, 2, Some(2))]),
    ),
    spec(
        "constraint_symmetric",
        "Symmetry",
        i::FLIP_HORIZONTAL,
        SKETCH,
        "CONSTRAINTS",
        sketch(&[sel("Entities", SKETCH_GEOM, 3, Some(3))]),
    )
    .tip("Makes two entities symmetric about a line: pick both, then the line."),
    spec(
        "constraint_parallel",
        "Parallel",
        i::PAUSE,
        SKETCH,
        "CONSTRAINTS",
        sketch(&[sel("Lines", &[K::SketchEntity], 2, Some(2))]),
    )
    .promoted(),
    spec(
        "constraint_perpendicular",
        "Perpendicular",
        i::ANGLE,
        SKETCH,
        "CONSTRAINTS",
        sketch(&[sel("Lines", &[K::SketchEntity], 2, Some(2))]),
    )
    .promoted(),
    spec(
        "constraint_tangent",
        "Tangent",
        i::CIRCLE_HALF,
        SKETCH,
        "CONSTRAINTS",
        sketch(&[sel("Curves", &[K::SketchEntity], 2, Some(2))]),
    )
    .promoted(),
    spec(
        "constraint_equal",
        "Equal",
        i::EQUALS,
        SKETCH,
        "CONSTRAINTS",
        sketch(&[sel("Entities", &[K::SketchEntity], 2, Some(2))]),
    ),
    spec(
        "constraint_fix",
        "Fix/Unfix",
        i::LOCK,
        SKETCH,
        "CONSTRAINTS",
        sketch(&[many("Entities", SKETCH_GEOM)]),
    ),
    spec(
        "insert_dxf",
        "Insert DXF",
        i::DOWNLOAD_SIMPLE,
        SKETCH,
        "INSERT",
        action(Action::InsertDxf),
    )
    .promoted()
    .tip("Adds the lines, arcs, circles and splines of a DXF file to the sketch."),
    spec(
        "sketch_save_dxf",
        "Save As DXF",
        i::EXPORT,
        SKETCH,
        "INSERT",
        action(Action::SaveSketchDxf),
    )
    .tip("Saves the sketch's curves as a DXF file."),
    spec(
        "finish_sketch",
        "Finish Sketch",
        i::CHECK,
        SKETCH,
        "FINISH SKETCH",
        action(Action::FinishSketch),
    )
    .promoted()
    .tip("Leaves the sketch and returns to the model."),
    // ---------------------------------------------------------------- not in the ribbon
    spec(
        "undo",
        "Undo",
        i::ARROW_COUNTER_CLOCKWISE,
        &[],
        "EDIT",
        action(Action::Undo),
    ),
    spec(
        "redo",
        "Redo",
        i::ARROW_CLOCKWISE,
        &[],
        "EDIT",
        action(Action::Redo),
    ),
    spec(
        "new_design",
        "New Design",
        i::FILE,
        &[],
        "FILE",
        action(Action::New),
    ),
    spec(
        "open",
        "Open",
        i::FOLDER_OPEN,
        &[],
        "FILE",
        action(Action::Open),
    ),
    spec(
        "save",
        "Save",
        i::FLOPPY_DISK,
        &[],
        "FILE",
        action(Action::Save),
    ),
    spec(
        "save_as",
        "Save As",
        i::FLOPPY_DISK,
        &[],
        "FILE",
        action(Action::SaveAs),
    ),
    spec(
        "export",
        "Export",
        i::EXPORT,
        &[],
        "FILE",
        action(Action::Export),
    )
    .tip("Writes bodies to a STEP, STL, OBJ or 3MF file."),
    spec(
        "command_palette",
        "Command Search",
        i::MAGNIFYING_GLASS,
        &[],
        "EDIT",
        action(Action::CommandPalette),
    ),
    spec(
        "fit_view",
        "Fit",
        i::CORNERS_OUT,
        &[],
        "VIEW",
        action(Action::FitView),
    ),
];

static SPECS: std::sync::LazyLock<Vec<CommandSpec>> =
    std::sync::LazyLock::new(|| COMMANDS.iter().map(|b| b.0).collect());

/// Every command, in toolbar order.
pub fn all() -> &'static [CommandSpec] {
    &SPECS
}

/// Look up a command by id.
pub fn find(id: &str) -> Option<&'static CommandSpec> {
    all().iter().find(|c| c.id == id)
}

/// Group names of `tab`, in order of first appearance.
pub fn groups(tab: RibbonTab) -> Vec<&'static str> {
    let mut groups: Vec<&'static str> = Vec::new();
    for c in all().iter().filter(|c| c.tabs.contains(&tab)) {
        if !groups.contains(&c.group) {
            groups.push(c.group);
        }
    }
    groups
}

/// Commands of `group` on `tab`, in order.
pub fn in_group(tab: RibbonTab, group: &str) -> impl Iterator<Item = &'static CommandSpec> {
    all()
        .iter()
        .filter(move |c| c.tabs.contains(&tab) && c.group == group)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique() {
        let mut ids: Vec<_> = all().iter().map(|c| c.id).collect();
        ids.sort_unstable();
        let before = ids.len();
        ids.dedup();
        assert_eq!(before, ids.len());
    }

    #[test]
    fn solid_tab_matches_fusion_groups() {
        assert_eq!(
            groups(RibbonTab::Solid),
            [
                "CREATE",
                "MODIFY",
                "ASSEMBLE",
                "CONSTRUCT",
                "INSPECT",
                "INSERT",
                "SELECT"
            ]
        );
        assert_eq!(
            groups(RibbonTab::Sketch),
            ["CREATE", "MODIFY", "CONSTRAINTS", "INSERT", "FINISH SKETCH"]
        );
    }

    #[test]
    fn every_tab_and_group_has_a_promoted_command() {
        for tab in RibbonTab::STANDARD.into_iter().chain([RibbonTab::Sketch]) {
            for group in groups(tab) {
                assert!(
                    in_group(tab, group).any(|c| c.promoted),
                    "{tab:?} {group} has no toolbar button"
                );
            }
        }
    }

    #[test]
    fn choice_defaults_are_in_range() {
        for c in all() {
            let inputs = match c.behavior {
                Behavior::Dialog { inputs, .. } | Behavior::Sketch { inputs } => inputs,
                Behavior::Action(_) => continue,
            };
            for input in inputs {
                if let InputKind::Choice { options, default } = input.kind {
                    assert!(default < options.len(), "{} / {}", c.id, input.label);
                }
            }
        }
    }
}
