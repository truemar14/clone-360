//! The File menu's work: New, Open, Save, Save As, and the unsaved-changes prompt.
//!
//! [`FileState`] remembers where the open design lives, its document id, and what was
//! last saved, so it can tell when the design has unsaved changes. Requests come from
//! the File menu, the app bar and shortcuts as [`FileRequest`]s; the app hands them to
//! [`FileState::handle`] and applies the returned [`Effect`]s (replace the document,
//! close the window, show a message). Native dialogs sit behind [`FileDialogs`] so the
//! whole flow is testable without a window.

use std::path::{Path, PathBuf};

use c360_io::native::{self, Manifest, NativeFile};
use c360_model::{Document, DocumentData};

/// Name shown for a design that has never been saved.
pub const UNTITLED: &str = "Untitled";

/// What the user asked the File menu to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileRequest {
    /// Start an empty design.
    New,
    /// Ask for a file and open it.
    Open,
    /// Open this file (command line, drag and drop).
    OpenPath(PathBuf),
    /// Save to the current file, or ask where if there is none.
    Save,
    /// Ask where, then save there.
    SaveAs,
    /// Close the window.
    Close,
}

impl FileRequest {
    /// Whether this request throws away the open design.
    fn discards(&self) -> bool {
        matches!(
            self,
            Self::New | Self::Open | Self::OpenPath(_) | Self::Close
        )
    }
}

/// A DXF file the shell needs picked; the app shows the dialog because it needs the
/// window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DxfRequest {
    /// Insert DXF: ask for a file to read.
    Insert,
    /// Save As DXF: ask where to write, suggesting `file_name`.
    Save {
        /// Suggested file name.
        file_name: String,
    },
}

/// Ask for a DXF file with the platform's dialog.
pub fn pick_dxf(frame: &eframe::Frame, request: &DxfRequest) -> Option<PathBuf> {
    let dialog = rfd::FileDialog::new()
        .add_filter("DXF drawing", &["dxf", "DXF"])
        .set_parent(frame);
    match request {
        DxfRequest::Insert => dialog.set_title("Insert DXF").pick_file(),
        DxfRequest::Save { file_name } => dialog
            .set_title("Save As DXF")
            .set_file_name(file_name)
            .save_file(),
    }
}

/// What the app must do after a request.
#[derive(Debug)]
pub enum Effect {
    /// Show this document instead of the current one.
    Replace(Box<Document>),
    /// Close the window now; unsaved changes were saved or discarded.
    Close,
    /// Show a short status message.
    Message(String),
}

/// The user's answer to the unsaved-changes prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptAnswer {
    /// Save, then go on.
    Save,
    /// Go on without saving.
    Discard,
    /// Do nothing.
    Cancel,
}

/// Native open and save dialogs.
pub trait FileDialogs {
    /// Ask for a design file to open.
    fn pick_open(&mut self, directory: Option<&Path>) -> Option<PathBuf>;
    /// Ask where to save, suggesting `file_name` in `directory`.
    fn pick_save(&mut self, directory: Option<&Path>, file_name: &str) -> Option<PathBuf>;
}

/// [`FileDialogs`] through the platform's own dialogs (XDG desktop portal on Linux, the
/// system dialogs on Windows and macOS), parented to the app window.
pub struct NativeDialogs<'a> {
    /// The app window, so the dialog is modal to it.
    pub frame: &'a eframe::Frame,
}

impl std::fmt::Debug for NativeDialogs<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeDialogs").finish_non_exhaustive()
    }
}

impl NativeDialogs<'_> {
    fn dialog(&self, title: &str, directory: Option<&Path>) -> rfd::FileDialog {
        let mut dialog = rfd::FileDialog::new()
            .set_title(title)
            .add_filter("Clone 360 design", &[native::EXTENSION])
            .set_parent(self.frame);
        if let Some(dir) = directory {
            dialog = dialog.set_directory(dir);
        }
        dialog
    }
}

impl FileDialogs for NativeDialogs<'_> {
    fn pick_open(&mut self, directory: Option<&Path>) -> Option<PathBuf> {
        self.dialog("Open Design", directory).pick_file()
    }

    fn pick_save(&mut self, directory: Option<&Path>, file_name: &str) -> Option<PathBuf> {
        self.dialog("Save Design As", directory)
            .set_file_name(file_name)
            .save_file()
    }
}

/// Where the open design lives and whether it has unsaved changes.
#[derive(Debug)]
pub struct FileState {
    path: Option<PathBuf>,
    manifest: Manifest,
    /// The design as last saved or opened; compared with the live document.
    saved: DocumentData,
    /// A request waiting for the user's answer to the unsaved-changes prompt.
    prompt: Option<FileRequest>,
    /// An error to show in a dialog.
    error: Option<String>,
    /// Set once the user agreed to close, so the next close request goes through.
    close_allowed: bool,
}

impl FileState {
    /// State for `document`, which has never been saved.
    pub fn new(document: &Document) -> Self {
        Self {
            path: None,
            manifest: Manifest::new(),
            saved: document.data().clone(),
            prompt: None,
            error: None,
            close_allowed: false,
        }
    }

    /// The file the design was opened from or last saved to.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The stable id stored in the file's manifest.
    pub fn document_id(&self) -> &str {
        &self.manifest.document_id
    }

    /// The design's name: the file name without extension, or [`UNTITLED`].
    pub fn display_name(&self) -> String {
        self.path
            .as_deref()
            .and_then(Path::file_stem)
            .map_or_else(|| UNTITLED.to_owned(), |s| s.to_string_lossy().into_owned())
    }

    /// Whether `document` differs from what was last saved.
    pub fn is_dirty(&self, document: &Document) -> bool {
        *document.data() != self.saved
    }

    /// The window title, marked when there are unsaved changes.
    pub fn window_title(&self, unsaved: bool) -> String {
        let star = if unsaved { "*" } else { "" };
        format!("{}{star} - {}", self.display_name(), crate::APP_NAME)
    }

    /// The request the unsaved-changes prompt is asking about, if it is open.
    pub fn pending_prompt(&self) -> Option<&FileRequest> {
        self.prompt.as_ref()
    }

    /// The error waiting to be shown, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Show `message` in the error dialog.
    pub fn show_error(&mut self, message: String) {
        self.error = Some(message);
    }

    /// Adopt a design recovered after a crash. It keeps the file it came from, so Save
    /// writes there, and counts as unsaved unless it matches that file.
    pub fn recovered(&mut self, file: NativeFile, original: Option<PathBuf>) -> Vec<Effect> {
        let document = file.into_document();
        *self = Self::new(&Document::new());
        if let Some(path) = original {
            match native::load(&path) {
                Ok(on_disk) => {
                    self.manifest = on_disk.manifest.clone();
                    self.saved = on_disk.into_document().data().clone();
                }
                Err(e) => log::warn!("recovered design's file {}: {e}", path.display()),
            }
            self.path = Some(path);
        }
        let name = self.display_name();
        log::info!("recovered unsaved work for {name}");
        vec![
            Effect::Replace(Box::new(document)),
            Effect::Message(format!("Recovered unsaved changes to {name}")),
        ]
    }

    /// Dismiss the error dialog.
    pub fn clear_error(&mut self) {
        self.error = None;
    }

    /// Whether a close request may go through without asking, given whether there are
    /// unsaved changes.
    pub fn close_allowed(&self, unsaved: bool) -> bool {
        self.close_allowed || !unsaved
    }

    /// Carry out `request` for `document`. Requests that would lose unsaved changes open
    /// the prompt instead and return nothing; answer it with [`FileState::answer`].
    pub fn handle(
        &mut self,
        request: FileRequest,
        document: &Document,
        dialogs: &mut dyn FileDialogs,
    ) -> Vec<Effect> {
        if self.prompt.is_some() {
            // The prompt is modal: a shortcut pressed behind it must not change its question.
            return Vec::new();
        }
        // Agreeing to close covers only closing; anything else asks again.
        let close_agreed = self.close_allowed && request == FileRequest::Close;
        self.close_allowed = false;
        if request.discards() && !close_agreed && self.is_dirty(document) {
            self.prompt = Some(request);
            return Vec::new();
        }
        self.perform(request, document, dialogs)
    }

    /// Answer the unsaved-changes prompt.
    pub fn answer(
        &mut self,
        answer: PromptAnswer,
        document: &Document,
        dialogs: &mut dyn FileDialogs,
    ) -> Vec<Effect> {
        let Some(request) = self.prompt.take() else {
            return Vec::new();
        };
        match answer {
            PromptAnswer::Cancel => Vec::new(),
            PromptAnswer::Discard => self.perform(request, document, dialogs),
            PromptAnswer::Save => {
                let mut effects = Vec::new();
                if !self.save(document, dialogs, false, &mut effects) {
                    // Save was cancelled or failed: keep the design open.
                    return effects;
                }
                effects.extend(self.perform(request, document, dialogs));
                effects
            }
        }
    }

    fn perform(
        &mut self,
        request: FileRequest,
        document: &Document,
        dialogs: &mut dyn FileDialogs,
    ) -> Vec<Effect> {
        let mut effects = Vec::new();
        match request {
            FileRequest::New => {
                let fresh = Document::new();
                *self = Self::new(&fresh);
                effects.push(Effect::Replace(Box::new(fresh)));
            }
            FileRequest::Open => {
                if let Some(path) = dialogs.pick_open(self.directory()) {
                    self.open(path, &mut effects);
                }
            }
            FileRequest::OpenPath(path) => self.open(path, &mut effects),
            FileRequest::Save => {
                self.save(document, dialogs, false, &mut effects);
            }
            FileRequest::SaveAs => {
                self.save(document, dialogs, true, &mut effects);
            }
            FileRequest::Close => {
                self.close_allowed = true;
                effects.push(Effect::Close);
            }
        }
        effects
    }

    fn open(&mut self, path: PathBuf, effects: &mut Vec<Effect>) {
        let native_ext = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(native::EXTENSION));
        if !native_ext {
            let ext = path
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_else(|| "this kind of".to_owned());
            self.error = Some(format!(
                "Could not open {}.\n\nClone 360 opens its own .c360 designs. Importing {ext} \
                 files is not available yet.",
                path.display()
            ));
            return;
        }
        match native::load(&path) {
            Ok(file) => {
                let warnings = file.warnings.clone();
                let manifest = file.manifest.clone();
                let document = file.into_document();
                *self = Self::new(&document);
                self.manifest = manifest;
                self.path = Some(path);
                log::info!(
                    "opened {}",
                    self.path.as_deref().unwrap_or(Path::new("")).display()
                );
                let mut text = format!("Opened {}", self.display_name());
                for warning in &warnings {
                    log::warn!("{warning}");
                }
                if let Some(first) = warnings.first() {
                    text = format!("{text} ({first})");
                }
                effects.push(Effect::Replace(Box::new(document)));
                effects.push(Effect::Message(text));
            }
            Err(e) => {
                log::error!("opening {}: {e}", path.display());
                self.error = Some(format!("Could not open {}.\n\n{e}", path.display()));
            }
        }
    }

    /// Save, asking for a path if there is none or `ask` is set. Returns whether the
    /// design was written.
    fn save(
        &mut self,
        document: &Document,
        dialogs: &mut dyn FileDialogs,
        ask: bool,
        effects: &mut Vec<Effect>,
    ) -> bool {
        let path = match (&self.path, ask) {
            (Some(path), false) => path.clone(),
            _ => {
                let suggested = format!("{}.{}", self.display_name(), native::EXTENSION);
                let Some(path) = dialogs.pick_save(self.directory(), &suggested) else {
                    return false;
                };
                with_extension(path)
            }
        };
        let file = NativeFile {
            manifest: self.manifest.clone(),
            data: document.data().clone(),
            caches: Vec::new(),
            warnings: Vec::new(),
        };
        match native::save(&path, &file) {
            Ok(manifest) => {
                self.manifest = manifest;
                self.saved = file.data;
                self.path = Some(path);
                log::info!(
                    "saved {}",
                    self.path.as_deref().unwrap_or(Path::new("")).display()
                );
                effects.push(Effect::Message(format!("Saved {}", self.display_name())));
                true
            }
            Err(e) => {
                log::error!("saving {}: {e}", path.display());
                self.error = Some(format!("Could not save {}.\n\n{e}", path.display()));
                false
            }
        }
    }

    fn directory(&self) -> Option<&Path> {
        self.path
            .as_deref()
            .and_then(Path::parent)
            .filter(|p| !p.as_os_str().is_empty())
    }

    /// Draw the unsaved-changes prompt and the error dialog. Returns the prompt's answer
    /// on the frame the user gives one.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<PromptAnswer> {
        let mut answer = None;
        if let Some(request) = &self.prompt {
            let action = match request {
                FileRequest::Close => "closing",
                FileRequest::New => "starting a new design",
                _ => "opening another design",
            };
            let name = self.display_name();
            let response = egui::Modal::new(egui::Id::unique("unsaved_changes")).show(ctx, |ui| {
                ui.set_max_width(360.0);
                ui.heading("Unsaved changes");
                ui.add_space(4.0);
                ui.label(format!(
                    "Save changes to \u{201c}{name}\u{201d} before {action}?"
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        answer = Some(PromptAnswer::Save);
                    }
                    if ui.button("Don't Save").clicked() {
                        answer = Some(PromptAnswer::Discard);
                    }
                    if ui.button("Cancel").clicked() {
                        answer = Some(PromptAnswer::Cancel);
                    }
                });
            });
            if answer.is_none() && response.should_close() {
                answer = Some(PromptAnswer::Cancel);
            }
        } else if let Some(error) = &self.error {
            let mut close = false;
            let response = egui::Modal::new(egui::Id::unique("file_error")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.heading("File error");
                ui.add_space(4.0);
                ui.label(error);
                ui.add_space(8.0);
                close = ui.button("OK").clicked();
            });
            if close || response.should_close() {
                self.error = None;
            }
        }
        answer
    }
}

/// Add `.c360` unless the user typed it.
fn with_extension(path: PathBuf) -> PathBuf {
    let has = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(native::EXTENSION));
    if has {
        path
    } else {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(".");
        name.push(native::EXTENSION);
        path.with_file_name(name)
    }
}

#[cfg(test)]
mod tests {
    use c360_model::Unit;

    use super::*;

    /// Dialogs that return scripted answers and record what was asked.
    #[derive(Debug, Default)]
    struct Scripted {
        open: Vec<Option<PathBuf>>,
        save: Vec<Option<PathBuf>>,
        suggested: Vec<String>,
    }

    impl FileDialogs for Scripted {
        fn pick_open(&mut self, _: Option<&Path>) -> Option<PathBuf> {
            self.open.remove(0)
        }
        fn pick_save(&mut self, _: Option<&Path>, file_name: &str) -> Option<PathBuf> {
            self.suggested.push(file_name.to_owned());
            self.save.remove(0)
        }
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "c360-ui-file-{tag}-{}-{}",
                std::process::id(),
                Manifest::new().document_id
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn edit(doc: &mut Document, name: &str) {
        doc.add_user_parameter(name, "5 mm", Unit::Millimeter, "")
            .unwrap();
    }

    fn replaced(effects: Vec<Effect>) -> Option<Document> {
        effects.into_iter().find_map(|e| match e {
            Effect::Replace(doc) => Some(*doc),
            _ => None,
        })
    }

    #[test]
    fn save_as_then_open_round_trips() {
        let dir = TempDir::new("roundtrip");
        let mut doc = Document::new();
        let mut file = FileState::new(&doc);
        assert!(!file.is_dirty(&doc));
        edit(&mut doc, "width");
        assert!(file.is_dirty(&doc));
        assert_eq!(
            file.window_title(file.is_dirty(&doc)),
            "Untitled* - Clone 360"
        );

        // Save with no path asks where; the extension is added.
        let mut dialogs = Scripted {
            save: vec![Some(dir.0.join("bracket"))],
            ..Default::default()
        };
        let effects = file.handle(FileRequest::Save, &doc, &mut dialogs);
        assert!(matches!(&effects[..], [Effect::Message(m)] if m == "Saved bracket"));
        assert_eq!(dialogs.suggested, ["Untitled.c360"]);
        assert_eq!(file.path(), Some(dir.0.join("bracket.c360").as_path()));
        assert!(!file.is_dirty(&doc));
        assert_eq!(
            file.window_title(file.is_dirty(&doc)),
            "bracket - Clone 360"
        );
        let id = file.document_id().to_owned();

        // A second Save writes in place without asking.
        edit(&mut doc, "height");
        let effects = file.handle(FileRequest::Save, &doc, &mut Scripted::default());
        assert_eq!(effects.len(), 1);
        assert!(!file.is_dirty(&doc));

        // Open it in a fresh state.
        let mut other = FileState::new(&Document::new());
        let mut dialogs = Scripted {
            open: vec![Some(dir.0.join("bracket.c360"))],
            ..Default::default()
        };
        let opened = replaced(other.handle(FileRequest::Open, &Document::new(), &mut dialogs))
            .expect("open replaces the document");
        assert_eq!(opened.data(), doc.data());
        assert!(!other.is_dirty(&opened));
        assert_eq!(other.document_id(), id, "the document id survives a reopen");
        assert_eq!(other.display_name(), "bracket");
    }

    #[test]
    fn save_as_keeps_the_document_id_and_moves_the_path() {
        let dir = TempDir::new("saveas");
        let doc = Document::new();
        let mut file = FileState::new(&doc);
        let id = file.document_id().to_owned();
        let mut dialogs = Scripted {
            save: vec![Some(dir.0.join("a.c360")), Some(dir.0.join("b.C360"))],
            ..Default::default()
        };
        file.handle(FileRequest::SaveAs, &doc, &mut dialogs);
        file.handle(FileRequest::SaveAs, &doc, &mut dialogs);
        assert_eq!(dialogs.suggested, ["Untitled.c360", "a.c360"]);
        assert_eq!(file.path(), Some(dir.0.join("b.C360").as_path()));
        assert_eq!(file.document_id(), id);
        assert!(dir.0.join("a.c360").exists() && dir.0.join("b.C360").exists());
    }

    #[test]
    fn cancelled_dialogs_change_nothing() {
        let mut doc = Document::new();
        edit(&mut doc, "w");
        let mut file = FileState::new(&Document::new());
        let mut dialogs = Scripted {
            open: vec![None],
            save: vec![None, None],
            ..Default::default()
        };
        assert!(
            file.handle(FileRequest::SaveAs, &doc, &mut dialogs)
                .is_empty()
        );
        assert!(
            file.handle(FileRequest::Save, &doc, &mut dialogs)
                .is_empty()
        );
        assert!(file.is_dirty(&doc));
        assert!(file.path().is_none());
        // Open on a clean state asks, gets nothing, and keeps the design.
        let clean = Document::new();
        let mut clean_file = FileState::new(&clean);
        assert!(
            clean_file
                .handle(FileRequest::Open, &clean, &mut dialogs)
                .is_empty()
        );
    }

    #[test]
    fn unsaved_changes_prompt_before_new_open_and_close() {
        let mut doc = Document::new();
        let mut file = FileState::new(&doc);
        edit(&mut doc, "w");
        let mut dialogs = Scripted::default();

        for request in [
            FileRequest::New,
            FileRequest::Open,
            FileRequest::OpenPath("x.c360".into()),
            FileRequest::Close,
        ] {
            assert!(file.handle(request.clone(), &doc, &mut dialogs).is_empty());
            assert_eq!(file.pending_prompt(), Some(&request));
            assert!(!file.close_allowed(file.is_dirty(&doc)));
            // Cancel leaves everything as it was.
            assert!(
                file.answer(PromptAnswer::Cancel, &doc, &mut dialogs)
                    .is_empty()
            );
            assert!(file.pending_prompt().is_none());
            assert!(file.is_dirty(&doc));
        }

        // Don't Save goes on and throws the changes away.
        file.handle(FileRequest::New, &doc, &mut dialogs);
        let fresh = replaced(file.answer(PromptAnswer::Discard, &doc, &mut dialogs)).unwrap();
        assert!(fresh.parameters().by_name("w").is_none());
        assert!(!file.is_dirty(&fresh));
    }

    #[test]
    fn save_from_the_prompt_then_close() {
        let dir = TempDir::new("prompt");
        let mut doc = Document::new();
        let mut file = FileState::new(&doc);
        edit(&mut doc, "w");
        let mut dialogs = Scripted {
            save: vec![None, Some(dir.0.join("kept.c360"))],
            ..Default::default()
        };
        file.handle(FileRequest::Close, &doc, &mut dialogs);
        // Cancelling the save dialog keeps the window open.
        let effects = file.answer(PromptAnswer::Save, &doc, &mut dialogs);
        assert!(effects.is_empty());
        assert!(!file.close_allowed(file.is_dirty(&doc)));

        file.handle(FileRequest::Close, &doc, &mut dialogs);
        let effects = file.answer(PromptAnswer::Save, &doc, &mut dialogs);
        assert!(matches!(&effects[..], [Effect::Message(_), Effect::Close]));
        assert!(file.close_allowed(file.is_dirty(&doc)));
        assert!(dir.0.join("kept.c360").exists());
    }

    #[test]
    fn clean_documents_close_and_switch_without_asking() {
        let doc = Document::new();
        let mut file = FileState::new(&doc);
        assert!(file.close_allowed(file.is_dirty(&doc)));
        let effects = file.handle(FileRequest::Close, &doc, &mut Scripted::default());
        assert!(matches!(&effects[..], [Effect::Close]));
        let effects = file.handle(FileRequest::New, &doc, &mut Scripted::default());
        assert!(replaced(effects).is_some());
    }

    #[test]
    fn open_errors_keep_the_design_and_report() {
        let dir = TempDir::new("errors");
        let bad = dir.0.join("bad.c360");
        // (also covers a .c360 that is not a ZIP)
        std::fs::write(&bad, b"not a zip").unwrap();
        let doc = Document::new();
        let mut file = FileState::new(&doc);
        for path in [bad.clone(), dir.0.join("missing.c360")] {
            let effects = file.handle(FileRequest::OpenPath(path), &doc, &mut Scripted::default());
            assert!(effects.is_empty());
            assert!(
                file.error()
                    .is_some_and(|e| e.starts_with("Could not open"))
            );
            file.clear_error();
        }
        assert!(file.path().is_none());
    }

    #[test]
    fn save_errors_keep_the_changes_unsaved() {
        let dir = TempDir::new("saveerr");
        let mut doc = Document::new();
        let mut file = FileState::new(&doc);
        edit(&mut doc, "w");
        let mut dialogs = Scripted {
            save: vec![Some(dir.0.join("no-such-dir").join("x.c360"))],
            ..Default::default()
        };
        file.handle(FileRequest::Save, &doc, &mut dialogs);
        assert!(
            file.error()
                .is_some_and(|e| e.starts_with("Could not save"))
        );
        assert!(file.is_dirty(&doc));
        assert!(file.path().is_none());
    }

    #[test]
    fn agreeing_to_close_does_not_skip_later_prompts() {
        let mut doc = Document::new();
        let mut file = FileState::new(&doc);
        edit(&mut doc, "w");
        let mut dialogs = Scripted::default();
        file.handle(FileRequest::Close, &doc, &mut dialogs);
        let effects = file.answer(PromptAnswer::Discard, &doc, &mut dialogs);
        assert!(matches!(&effects[..], [Effect::Close]));
        // The window did not close after all; New must still ask.
        assert!(file.handle(FileRequest::New, &doc, &mut dialogs).is_empty());
        assert_eq!(file.pending_prompt(), Some(&FileRequest::New));
    }

    #[test]
    fn requests_behind_an_open_prompt_are_ignored() {
        let mut doc = Document::new();
        let mut file = FileState::new(&doc);
        edit(&mut doc, "w");
        let mut dialogs = Scripted::default();
        file.handle(FileRequest::Close, &doc, &mut dialogs);
        assert!(file.handle(FileRequest::New, &doc, &mut dialogs).is_empty());
        assert!(
            file.handle(FileRequest::Save, &doc, &mut dialogs)
                .is_empty()
        );
        assert_eq!(file.pending_prompt(), Some(&FileRequest::Close));
    }

    #[test]
    fn other_formats_get_a_clear_message() {
        let doc = Document::new();
        let mut file = FileState::new(&doc);
        file.handle(
            FileRequest::OpenPath("part.STEP".into()),
            &doc,
            &mut Scripted::default(),
        );
        let error = file.error().unwrap();
        assert!(
            error.contains(".STEP files is not available yet"),
            "{error}"
        );
    }

    #[test]
    fn bare_file_names_give_no_empty_directory() {
        let mut file = FileState::new(&Document::new());
        file.path = Some("part.c360".into());
        assert_eq!(file.directory(), None);
        file.path = Some("/tmp/part.c360".into());
        assert_eq!(file.directory(), Some(Path::new("/tmp")));
    }

    #[test]
    fn extension_is_added_once() {
        assert_eq!(with_extension("a/b".into()), PathBuf::from("a/b.c360"));
        assert_eq!(with_extension("a/b.c360".into()), PathBuf::from("a/b.c360"));
        assert_eq!(
            with_extension("a/b.v2".into()),
            PathBuf::from("a/b.v2.c360")
        );
    }

    #[test]
    fn prompt_renders_headless() {
        let ctx = egui::Context::default();
        let mut doc = Document::new();
        let mut file = FileState::new(&doc);
        edit(&mut doc, "w");
        file.handle(FileRequest::Close, &doc, &mut Scripted::default());
        for _ in 0..2 {
            let mut answer = None;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                answer = file.show(ui.ctx());
            });
            output.textures_delta.clear();
            assert_eq!(answer, None, "no click, no answer");
        }
        assert!(file.pending_prompt().is_some());
    }
}
