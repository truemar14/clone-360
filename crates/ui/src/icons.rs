//! Icon glyphs from the Phosphor icon font (regular weight).
//!
//! The font is vendored in `assets/fonts/Phosphor.ttf` (MIT, see `assets/fonts/README.md`)
//! and registered as a fallback of the proportional font family by [`install`], so the
//! constants below can be mixed into any label text. Only the glyphs the shell uses are
//! listed; add more from <https://phosphoricons.com> (the codepoints match the
//! `egui-phosphor` crate's `regular` module).

/// Name of the egui font family that holds only the icon font.
pub const FONT_FAMILY: &str = "phosphor";

static FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/Phosphor.ttf");

/// Register the icon font as a proportional fallback and as its own family.
pub fn install(fonts: &mut egui::FontDefinitions) {
    fonts.font_data.insert(
        FONT_FAMILY.to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(FONT_BYTES)),
    );
    fonts
        .families
        .entry(egui::FontFamily::Name(FONT_FAMILY.into()))
        .or_default()
        .push(FONT_FAMILY.to_owned());
    if let Some(proportional) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        // After the text font so icons never shadow letters.
        let at = proportional.len().min(1);
        proportional.insert(at, FONT_FAMILY.to_owned());
    }
}
/// Phosphor `align-left` glyph.
pub const ALIGN_LEFT: &str = "\u{E50E}";
/// Phosphor `angle` glyph.
pub const ANGLE: &str = "\u{E7BC}";
/// Phosphor `arrow-arc-right` glyph.
pub const ARROW_ARC_RIGHT: &str = "\u{E016}";
/// Phosphor `arrow-bend-up-right` glyph.
pub const ARROW_BEND_UP_RIGHT: &str = "\u{E026}";
/// Phosphor `arrow-clockwise` glyph.
pub const ARROW_CLOCKWISE: &str = "\u{E036}";
/// Phosphor `arrow-counter-clockwise` glyph.
pub const ARROW_COUNTER_CLOCKWISE: &str = "\u{E038}";
/// Phosphor `arrow-fat-up` glyph.
pub const ARROW_FAT_UP: &str = "\u{E52E}";
/// Phosphor `arrows-horizontal` glyph.
pub const ARROWS_HORIZONTAL: &str = "\u{EB06}";
/// Phosphor `arrows-out` glyph.
pub const ARROWS_OUT: &str = "\u{E0A2}";
/// Phosphor `arrows-out-cardinal` glyph.
pub const ARROWS_OUT_CARDINAL: &str = "\u{E0A4}";
/// Phosphor `arrows-out-line-vertical` glyph.
pub const ARROWS_OUT_LINE_VERTICAL: &str = "\u{E536}";
/// Phosphor `barcode` glyph.
pub const BARCODE: &str = "\u{E0B8}";
/// Phosphor `bell` glyph.
pub const BELL: &str = "\u{E0CE}";
/// Phosphor `bezier-curve` glyph.
pub const BEZIER_CURVE: &str = "\u{EB00}";
/// Phosphor `bounding-box` glyph.
pub const BOUNDING_BOX: &str = "\u{E6CE}";
/// Phosphor `camera` glyph.
pub const CAMERA: &str = "\u{E10E}";
/// Phosphor `caret-down` glyph.
pub const CARET_DOWN: &str = "\u{E136}";
/// Phosphor `caret-left` glyph.
pub const CARET_LEFT: &str = "\u{E138}";
/// Phosphor `caret-right` glyph.
pub const CARET_RIGHT: &str = "\u{E13A}";
/// Phosphor `caret-up` glyph.
pub const CARET_UP: &str = "\u{E13C}";
/// Phosphor `chat-circle-text` glyph.
pub const CHAT_CIRCLE_TEXT: &str = "\u{E16E}";
/// Phosphor `check` glyph.
pub const CHECK: &str = "\u{E182}";
/// Phosphor `circle` glyph.
pub const CIRCLE: &str = "\u{E18A}";
/// Radio button (the active component).
pub const RADIO_BUTTON: &str = "\u{EB08}";
/// Push pin (a grounded component).
pub const PUSH_PIN: &str = "\u{E3E2}";
/// Phosphor `circle-dashed` glyph.
pub const CIRCLE_DASHED: &str = "\u{E602}";
/// Phosphor `circle-half` glyph.
pub const CIRCLE_HALF: &str = "\u{E18C}";
/// Phosphor `code` glyph.
pub const CODE: &str = "\u{E1BC}";
/// Phosphor `command` glyph.
pub const COMMAND: &str = "\u{E1C4}";
/// Phosphor `corners-out` glyph.
pub const CORNERS_OUT: &str = "\u{E1D0}";
/// Phosphor `crosshair` glyph.
pub const CROSSHAIR: &str = "\u{E1D6}";
/// Phosphor `cube` glyph.
pub const CUBE: &str = "\u{E1DA}";
/// Phosphor `cube-focus` glyph.
pub const CUBE_FOCUS: &str = "\u{ED0A}";
/// Phosphor `cube-transparent` glyph.
pub const CUBE_TRANSPARENT: &str = "\u{EC7C}";
/// Phosphor `cursor` glyph.
pub const CURSOR: &str = "\u{E1DC}";
/// Phosphor `cylinder` glyph.
pub const CYLINDER: &str = "\u{E8FC}";
/// Phosphor `database` glyph.
pub const DATABASE: &str = "\u{E1DE}";
/// Phosphor `diamond` glyph.
pub const DIAMOND: &str = "\u{E1EC}";
/// Phosphor `dot` glyph.
pub const DOT: &str = "\u{ECDE}";
/// Phosphor `dot-outline` glyph.
pub const DOT_OUTLINE: &str = "\u{ECE0}";
/// Phosphor `dots-nine` glyph.
pub const DOTS_NINE: &str = "\u{E1FC}";
/// Phosphor `download-simple` glyph.
pub const DOWNLOAD_SIMPLE: &str = "\u{E20C}";
/// Phosphor `drop` glyph.
pub const DROP: &str = "\u{E210}";
/// Phosphor `drop-half` glyph.
pub const DROP_HALF: &str = "\u{E566}";
/// Phosphor `engine` glyph.
pub const ENGINE: &str = "\u{EA80}";
/// Phosphor `export` glyph.
pub const EXPORT: &str = "\u{EAF0}";
/// Phosphor `eye` glyph.
pub const EYE: &str = "\u{E220}";
/// Phosphor `eye-slash` glyph.
pub const EYE_SLASH: &str = "\u{E224}";
/// Phosphor `file` glyph.
pub const FILE: &str = "\u{E230}";
/// Phosphor `file-svg` glyph.
pub const FILE_SVG: &str = "\u{ED08}";
/// Phosphor `flip-horizontal` glyph.
pub const FLIP_HORIZONTAL: &str = "\u{ED6A}";
/// Phosphor `floppy-disk` glyph.
pub const FLOPPY_DISK: &str = "\u{E248}";
/// Phosphor `folder-open` glyph.
pub const FOLDER_OPEN: &str = "\u{E256}";
/// Phosphor `folder-simple` glyph.
pub const FOLDER_SIMPLE: &str = "\u{E25A}";
/// Phosphor `function` glyph.
pub const FUNCTION: &str = "\u{EBE4}";
/// Phosphor `funnel` glyph.
pub const FUNNEL: &str = "\u{E266}";
/// Phosphor `gear` glyph.
pub const GEAR: &str = "\u{E270}";
/// Phosphor `gear-six` glyph.
pub const GEAR_SIX: &str = "\u{E272}";
/// Phosphor `globe-simple` glyph.
pub const GLOBE_SIMPLE: &str = "\u{E28E}";
/// Phosphor `grid-four` glyph.
pub const GRID_FOUR: &str = "\u{E296}";
/// Phosphor `hand` glyph.
pub const HAND: &str = "\u{E298}";
/// Phosphor `hexagon` glyph.
pub const HEXAGON: &str = "\u{E2AE}";
/// Phosphor `image` glyph.
pub const IMAGE: &str = "\u{E2CA}";
/// Phosphor `info` glyph.
pub const INFO: &str = "\u{E2CE}";
/// Phosphor `intersect` glyph.
pub const INTERSECT: &str = "\u{E2D2}";
/// Phosphor `intersect-square` glyph.
pub const INTERSECT_SQUARE: &str = "\u{E87A}";
/// Phosphor `keyboard` glyph.
pub const KEYBOARD: &str = "\u{E2D8}";
/// Phosphor `line-segment` glyph.
pub const LINE_SEGMENT: &str = "\u{E6D2}";
/// Phosphor `line-segments` glyph.
pub const LINE_SEGMENTS: &str = "\u{E6D4}";
/// Phosphor `link` glyph.
pub const LINK: &str = "\u{E2E2}";
/// Phosphor `link-break` glyph.
pub const LINK_BREAK: &str = "\u{E2E4}";
/// Phosphor `link-simple` glyph.
pub const LINK_SIMPLE: &str = "\u{E2E6}";
/// Phosphor `list` glyph.
pub const LIST: &str = "\u{E2F0}";
/// Phosphor `lock` glyph.
pub const LOCK: &str = "\u{E2FA}";
/// Phosphor `magnet` glyph.
pub const MAGNET: &str = "\u{E680}";
/// Phosphor `magnifying-glass` glyph.
pub const MAGNIFYING_GLASS: &str = "\u{E30C}";
/// Phosphor `magnifying-glass-plus` glyph.
pub const MAGNIFYING_GLASS_PLUS: &str = "\u{E310}";
/// Phosphor `minus` glyph.
pub const MINUS: &str = "\u{E32A}";
/// Phosphor `monitor` glyph.
pub const MONITOR: &str = "\u{E32E}";
/// Phosphor `moon` glyph.
pub const MOON: &str = "\u{E330}";
/// Phosphor `package` glyph.
pub const PACKAGE: &str = "\u{E390}";
/// Phosphor `paint-brush` glyph.
pub const PAINT_BRUSH: &str = "\u{E6F0}";
/// Phosphor `palette` glyph.
pub const PALETTE: &str = "\u{E6C8}";
/// Phosphor `parallelogram` glyph.
pub const PARALLELOGRAM: &str = "\u{ECC6}";
/// Phosphor `path` glyph.
pub const PATH: &str = "\u{E39C}";
/// Phosphor `pencil-ruler` glyph.
pub const PENCIL_RULER: &str = "\u{E906}";
/// Phosphor `pencil-simple` glyph.
pub const PENCIL_SIMPLE: &str = "\u{E3B4}";
/// Phosphor `planet` glyph.
pub const PLANET: &str = "\u{E652}";
/// Phosphor `play` glyph.
pub const PLAY: &str = "\u{E3D0}";
/// Phosphor `plus` glyph.
pub const PLUS: &str = "\u{E3D4}";
/// Phosphor `polygon` glyph.
pub const POLYGON: &str = "\u{E6D0}";
/// Phosphor `printer` glyph.
pub const PRINTER: &str = "\u{E3DC}";
/// Phosphor `puzzle-piece` glyph.
pub const PUZZLE_PIECE: &str = "\u{E596}";
/// Phosphor `question` glyph.
pub const QUESTION: &str = "\u{E3E8}";
/// Phosphor `rectangle` glyph.
pub const RECTANGLE: &str = "\u{E3F0}";
/// Phosphor `resize` glyph.
pub const RESIZE: &str = "\u{ED6E}";
/// Phosphor `ruler` glyph.
pub const RULER: &str = "\u{E6B8}";
/// Phosphor `scissors` glyph.
pub const SCISSORS: &str = "\u{EAE0}";
/// Phosphor `selection` glyph.
pub const SELECTION: &str = "\u{E69A}";
/// Phosphor `selection-foreground` glyph.
pub const SELECTION_FOREGROUND: &str = "\u{EAF6}";
/// Phosphor `shapes` glyph.
pub const SHAPES: &str = "\u{EC5E}";
/// Phosphor `skip-back` glyph.
pub const SKIP_BACK: &str = "\u{E5A4}";
/// Phosphor `skip-forward` glyph.
pub const SKIP_FORWARD: &str = "\u{E5A6}";
/// Phosphor `sliders-horizontal` glyph.
pub const SLIDERS_HORIZONTAL: &str = "\u{E434}";
/// Phosphor `sphere` glyph.
pub const SPHERE: &str = "\u{EE66}";
/// Phosphor `spiral` glyph.
pub const SPIRAL: &str = "\u{E9FA}";
/// Phosphor `square` glyph.
pub const SQUARE: &str = "\u{E45E}";
/// Phosphor `square-half` glyph.
pub const SQUARE_HALF: &str = "\u{E462}";
/// Phosphor `square-split-horizontal` glyph.
pub const SQUARE_SPLIT_HORIZONTAL: &str = "\u{E870}";
/// Phosphor `squares-four` glyph.
pub const SQUARES_FOUR: &str = "\u{E464}";
/// Phosphor `stack` glyph.
pub const STACK: &str = "\u{E466}";
/// Phosphor `star` glyph.
pub const STAR: &str = "\u{E46A}";
/// Phosphor `sticker` glyph.
pub const STICKER: &str = "\u{E5AC}";
/// Phosphor `sun` glyph.
pub const SUN: &str = "\u{E472}";
/// Phosphor `table` glyph.
pub const TABLE: &str = "\u{E476}";
/// Phosphor `target` glyph.
pub const TARGET: &str = "\u{E47C}";
/// Phosphor `text-t` glyph.
pub const TEXT_T: &str = "\u{E48A}";
/// Phosphor `trash` glyph.
pub const TRASH: &str = "\u{E4A6}";
/// Phosphor `triangle` glyph.
pub const TRIANGLE: &str = "\u{E4B0}";
/// Phosphor `unite` glyph.
pub const UNITE: &str = "\u{E87E}";
/// Phosphor `user-circle` glyph.
pub const USER_CIRCLE: &str = "\u{E4C4}";
/// Phosphor `warning` glyph.
pub const WARNING: &str = "\u{E4E0}";
/// Phosphor `wave-sine` glyph.
pub const WAVE_SINE: &str = "\u{EA9A}";
/// Phosphor `wrench` glyph.
pub const WRENCH: &str = "\u{E5D4}";
/// Phosphor `x` glyph.
pub const X: &str = "\u{E4F6}";
/// Phosphor `equals` glyph.
pub const EQUALS: &str = "\u{E21C}";
/// Phosphor `pause` glyph.
pub const PAUSE: &str = "\u{E39E}";
