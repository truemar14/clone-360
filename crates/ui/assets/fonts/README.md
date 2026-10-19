# Bundled fonts

| File | Source | License |
|---|---|---|
| `Phosphor.ttf` | [Phosphor Icons](https://phosphoricons.com) regular weight, as packaged by the [`egui-phosphor`](https://github.com/amPerl/egui-phosphor) crate 0.14.0 (`res/Phosphor.ttf`) | MIT (`Phosphor-LICENSE`); the egui-phosphor packaging is MIT OR Apache-2.0 (`egui-phosphor-LICENSE-MIT`) |

The font is vendored instead of depending on `egui-phosphor` because that crate pins an older
egui release. Codepoints in `src/icons.rs` are copied from its `regular` module.
