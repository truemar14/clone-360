//! Autosave and crash recovery.
//!
//! While a design has unsaved changes, [`Autosave`] writes it every few minutes to a
//! recovery folder, next to a small JSON note saying where the design came from. Each
//! running window holds an exclusive lock on its own `<session>.lock` file. A crash, a
//! power cut or `kill -9` leaves the design and note behind and the operating system drops
//! the lock, so the next start finds them ([`RecoveryStore::orphans`]) and offers to
//! recover the work. A clean exit, a save, or a design with no unsaved changes removes the
//! recovery files.
//!
//! | Platform | Recovery folder |
//! |---|---|
//! | Linux, BSD | `$XDG_STATE_HOME/clone-360/recovery` (default `~/.local/state/...`) |
//! | macOS | `~/Library/Application Support/io.github.truemar14.Clone360/recovery` |
//! | Windows | `%LOCALAPPDATA%\io.github.truemar14.Clone360\recovery` |
//!
//! `C360_RECOVERY_DIR` overrides the folder on every platform.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use c360_io::native::{self, Manifest, NativeFile};
use c360_model::{Document, DocumentData};
use serde::{Deserialize, Serialize};

use crate::prefs::APP_ID;

/// Default minutes between autosaves.
pub const DEFAULT_MINUTES: u32 = 3;

/// Largest interval offered, in minutes.
pub const MAX_MINUTES: u32 = 60;

const LOCK: &str = "lock";
const NOTE: &str = "json";

/// The note saved next to each recovery design.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecoveryNote {
    /// The file the design was opened from or last saved to, if any.
    pub original: Option<PathBuf>,
    /// The design's name as the window showed it.
    pub name: String,
    /// When the design was written, in seconds since the Unix epoch.
    pub saved_at: u64,
    /// Version of the app that wrote it.
    pub app_version: String,
}

impl RecoveryNote {
    /// How long ago the design was written, for display ("5 minutes ago").
    pub fn age(&self, now: SystemTime) -> String {
        let now = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let secs = now.saturating_sub(self.saved_at);
        match secs {
            0..60 => "less than a minute ago".to_owned(),
            60..120 => "1 minute ago".to_owned(),
            120..3600 => format!("{} minutes ago", secs / 60),
            3600..7200 => "1 hour ago".to_owned(),
            7200..172_800 => format!("{} hours ago", secs / 3600),
            _ => format!("{} days ago", secs / 86_400),
        }
    }
}

/// Work left behind by a window that did not close cleanly.
#[derive(Debug)]
pub struct Orphan {
    /// Session id (file stem).
    pub id: String,
    /// What the note says about the design.
    pub note: RecoveryNote,
    /// The saved design.
    pub design: PathBuf,
    /// Held while the orphan is listed, so a second window does not offer it too.
    lock: File,
}

/// The recovery folder and this window's lock in it.
#[derive(Debug)]
pub struct RecoveryStore {
    dir: PathBuf,
    session: String,
    /// Held for the life of the window.
    lock: Option<File>,
}

impl RecoveryStore {
    /// Open the recovery folder `dir` for a new session and take its lock.
    pub fn open(dir: impl Into<PathBuf>) -> std::io::Result<Self> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)?;
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        // Unique per process and per window within it.
        static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let session = format!("session-{time}-{}-{n}", std::process::id());
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(format!("{session}.{LOCK}")))?;
        lock.try_lock().map_err(|e| match e {
            TryLockError::Error(e) => e,
            TryLockError::WouldBlock => std::io::Error::other("recovery lock is taken"),
        })?;
        Ok(Self {
            dir,
            session,
            lock: Some(lock),
        })
    }

    /// Open the folder for this user on this platform.
    pub fn for_user() -> Option<Self> {
        let dir = default_dir()?;
        match Self::open(&dir) {
            Ok(store) => Some(store),
            Err(e) => {
                log::warn!("autosave is off: cannot use {}: {e}", dir.display());
                None
            }
        }
    }

    /// The recovery folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// This window's session id.
    pub fn session(&self) -> &str {
        &self.session
    }

    fn path(&self, session: &str, ext: &str) -> PathBuf {
        self.dir.join(format!("{session}.{ext}"))
    }

    /// Where this window's design is written.
    pub fn design_path(&self) -> PathBuf {
        self.path(&self.session, native::EXTENSION)
    }

    /// Write `data` as this window's recovery design, then its note.
    pub fn write(&self, data: DocumentData, note: &RecoveryNote) -> Result<(), String> {
        write_files(
            &self.design_path(),
            &self.path(&self.session, NOTE),
            data,
            note,
        )
    }

    /// Remove this window's design and note (the design was saved or has no changes).
    pub fn clear(&self) {
        remove(&self.path(&self.session, NOTE));
        remove(&self.design_path());
    }

    /// Work left by windows that are no longer running, newest first. Each orphan is
    /// locked until it is recovered, discarded or dropped.
    pub fn orphans(&self) -> Vec<Orphan> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != NOTE) {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if id == self.session {
                continue;
            }
            let Ok(lock) = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(self.path(id, LOCK))
            else {
                continue;
            };
            if lock.try_lock().is_err() {
                // Its window is still open.
                continue;
            }
            let design = self.path(id, native::EXTENSION);
            let note = std::fs::read(&path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<RecoveryNote>(&bytes).ok());
            match note {
                Some(note) if design.is_file() => found.push(Orphan {
                    id: id.to_owned(),
                    note,
                    design,
                    lock,
                }),
                _ => {
                    // Half written when the app died: nothing to offer.
                    log::warn!("removing incomplete recovery data {id}");
                    discard_files(&self.dir, id, lock);
                }
            }
        }
        // Locks left by windows that closed between writing nothing and exiting.
        self.sweep_stale_locks();
        found.sort_by_key(|o| std::cmp::Reverse(o.note.saved_at));
        found
    }

    fn sweep_stale_locks(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != LOCK) {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if id == self.session || self.path(id, NOTE).exists() {
                continue;
            }
            if let Ok(file) = File::open(&path)
                && file.try_lock().is_ok()
            {
                drop(file);
                remove(&path);
            }
        }
    }

    /// Read an orphan's design. The orphan's files stay until [`RecoveryStore::discard`].
    pub fn load(orphan: &Orphan) -> Result<NativeFile, String> {
        native::load(&orphan.design).map_err(|e| e.to_string())
    }

    /// Delete an orphan's files.
    pub fn discard(&self, orphan: Orphan) {
        discard_files(&self.dir, &orphan.id, orphan.lock);
    }

    /// The window is closing normally: remove everything of this session.
    pub fn close(mut self) {
        self.clear();
        if let Some(lock) = self.lock.take() {
            drop(lock);
            remove(&self.path(&self.session, LOCK));
        }
    }

    /// Release the lock and leave the files, as a crash would. For tests.
    #[doc(hidden)]
    pub fn abandon(mut self) {
        self.lock = None;
    }
}

fn write_files(
    design: &Path,
    note_path: &Path,
    data: DocumentData,
    note: &RecoveryNote,
) -> Result<(), String> {
    let file = NativeFile {
        manifest: Manifest::new(),
        data,
        caches: Vec::new(),
        warnings: Vec::new(),
    };
    native::save(design, &file).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec_pretty(note).map_err(|e| e.to_string())?;
    let tmp = note_path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, note_path).map_err(|e| e.to_string())
}

fn discard_files(dir: &Path, id: &str, lock: File) {
    remove(&dir.join(format!("{id}.{NOTE}")));
    remove(&dir.join(format!("{id}.{}", native::EXTENSION)));
    drop(lock);
    remove(&dir.join(format!("{id}.{LOCK}")));
}

fn remove(path: &Path) {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log::warn!("could not remove {}: {e}", path.display()),
    }
}

/// The recovery folder for this user on this platform.
pub fn default_dir() -> Option<PathBuf> {
    let env = |name: &str| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    if let Some(dir) = env("C360_RECOVERY_DIR") {
        return Some(dir);
    }
    dir_for(
        std::env::consts::OS,
        std::env::home_dir(),
        env("XDG_STATE_HOME"),
        env("LOCALAPPDATA"),
    )
}

fn dir_for(
    os: &str,
    home: Option<PathBuf>,
    xdg_state_home: Option<PathBuf>,
    local_app_data: Option<PathBuf>,
) -> Option<PathBuf> {
    Some(match os {
        "macos" => home?
            .join("Library/Application Support")
            .join(APP_ID)
            .join("recovery"),
        "windows" => local_app_data?.join(APP_ID).join("recovery"),
        _ => xdg_state_home
            .or_else(|| home.map(|h| h.join(".local/state")))?
            .join("clone-360/recovery"),
    })
}

/// What [`Autosave::tick`] needs to know about the open design.
#[derive(Debug, Clone, Copy)]
pub struct DesignState<'a> {
    /// The document.
    pub document: &'a Document,
    /// Whether it differs from what was last saved.
    pub unsaved: bool,
    /// The file it was opened from or saved to.
    pub path: Option<&'a Path>,
    /// Its display name.
    pub name: &'a str,
}

/// Writes recovery data on a timer while the design has unsaved changes.
#[derive(Debug)]
pub struct Autosave {
    store: Option<RecoveryStore>,
    interval: Option<Duration>,
    /// When the design first had changes that are not in the recovery file.
    pending_since: Option<Instant>,
    /// Document revision in the recovery file, or `None` when nothing is written.
    written: Option<u64>,
    /// The write in progress, off the UI thread.
    writer: Option<JoinHandle<Result<(), String>>>,
    /// Orphans found at start, waiting for the user.
    orphans: Vec<Orphan>,
}

impl Default for Autosave {
    fn default() -> Self {
        Self::new(None, DEFAULT_MINUTES)
    }
}

impl Autosave {
    /// Autosave into `store` every `minutes` (0 turns it off).
    pub fn new(store: Option<RecoveryStore>, minutes: u32) -> Self {
        let orphans = store
            .as_ref()
            .map(RecoveryStore::orphans)
            .unwrap_or_default();
        for orphan in &orphans {
            log::info!(
                "found unsaved work from a previous session: {} ({})",
                orphan.note.name,
                orphan.design.display()
            );
        }
        let mut autosave = Self {
            store,
            interval: None,
            pending_since: None,
            written: None,
            writer: None,
            orphans,
        };
        autosave.set_minutes(minutes);
        autosave
    }

    /// Change the interval; 0 turns autosave off.
    pub fn set_minutes(&mut self, minutes: u32) {
        self.interval =
            (minutes > 0).then(|| Duration::from_secs(u64::from(minutes.min(MAX_MINUTES)) * 60));
    }

    /// The store, if autosave can write anywhere.
    pub fn store(&self) -> Option<&RecoveryStore> {
        self.store.as_ref()
    }

    /// Work from previous sessions that the user has not yet recovered or discarded.
    pub fn orphans(&self) -> &[Orphan] {
        &self.orphans
    }

    /// Take orphan `index` off the list to recover it: returns its design and deletes its
    /// files, since this window's own autosave takes over from here.
    pub fn recover(&mut self, index: usize) -> Option<Result<NativeFile, String>> {
        if index >= self.orphans.len() {
            return None;
        }
        let orphan = self.orphans.remove(index);
        let result = RecoveryStore::load(&orphan);
        match &result {
            Ok(_) => {
                log::info!("recovered {}", orphan.design.display());
                if let Some(store) = &self.store {
                    store.discard(orphan);
                }
            }
            Err(e) => {
                // Keep the files for a later attempt or by hand.
                log::error!("recovering {}: {e}", orphan.design.display());
            }
        }
        Some(result)
    }

    /// Delete orphan `index` without opening it.
    pub fn discard(&mut self, index: usize) {
        if index < self.orphans.len() {
            let orphan = self.orphans.remove(index);
            log::info!("discarded recovery data {}", orphan.design.display());
            if let Some(store) = &self.store {
                store.discard(orphan);
            }
        }
    }

    /// Stop listing the orphans for now; they are offered again at the next start.
    pub fn defer_orphans(&mut self) {
        self.orphans.clear();
    }

    /// The design was replaced (New, Open, recover): forget what was written for the old
    /// one.
    pub fn reset(&mut self) {
        self.finish_write();
        self.pending_since = None;
        self.written = None;
        if let Some(store) = &self.store {
            store.clear();
        }
    }

    /// Call once a frame. Writes when the design has had unsaved changes for an interval
    /// and removes the recovery files once it has none. Returns how long until the next
    /// write is due, so the caller can schedule a repaint.
    pub fn tick(&mut self, design: DesignState<'_>, now: Instant) -> Option<Duration> {
        self.poll_writer();
        let (Some(store), Some(interval)) = (&self.store, self.interval) else {
            return None;
        };
        if !design.unsaved {
            self.pending_since = None;
            if self.written.is_some() || self.writer.is_some() {
                // Saved since the last autosave: wait for a write still in flight so it
                // cannot recreate the file after it is removed.
                self.finish_write();
                self.written = None;
                if let Some(store) = &self.store {
                    store.clear();
                }
            }
            return None;
        }
        let revision = design.document.revision();
        if self.written == Some(revision) {
            self.pending_since = None;
            return None;
        }
        let since = *self.pending_since.get_or_insert(now);
        let due = since + interval;
        if now < due {
            return Some(due - now);
        }
        if self.writer.is_some() {
            // Still writing the last one; try again next frame.
            return Some(Duration::from_millis(250));
        }
        let note = RecoveryNote {
            original: design.path.map(Path::to_path_buf),
            name: design.name.to_owned(),
            saved_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
        };
        let data = design.document.data().clone();
        let (design_path, note_path) = (store.design_path(), store.path(&store.session, NOTE));
        self.writer = std::thread::Builder::new()
            .name("autosave".into())
            .spawn(move || write_files(&design_path, &note_path, data, &note))
            .map_err(|e| log::error!("autosave: cannot start a thread: {e}"))
            .ok();
        self.written = Some(revision);
        self.pending_since = None;
        None
    }

    /// Write now, on this thread, if there is anything unsaved (for tests and shutdown).
    pub fn write_now(&mut self, design: DesignState<'_>) -> Result<(), String> {
        self.finish_write();
        let Some(store) = &self.store else {
            return Ok(());
        };
        if !design.unsaved {
            return Ok(());
        }
        let note = RecoveryNote {
            original: design.path.map(Path::to_path_buf),
            name: design.name.to_owned(),
            saved_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
        };
        store.write(design.document.data().clone(), &note)?;
        self.written = Some(design.document.revision());
        Ok(())
    }

    fn poll_writer(&mut self) {
        if self.writer.as_ref().is_some_and(JoinHandle::is_finished) {
            self.finish_write();
        }
    }

    fn finish_write(&mut self) {
        if let Some(writer) = self.writer.take() {
            match writer.join() {
                Ok(Ok(())) => log::info!("autosaved recovery data"),
                Ok(Err(e)) => {
                    log::error!("autosave failed: {e}");
                    self.written = None;
                }
                Err(_) => {
                    log::error!("autosave thread panicked");
                    self.written = None;
                }
            }
        }
    }

    /// The window is closing normally: remove this session's recovery files.
    pub fn close(&mut self) {
        self.finish_write();
        // Orphans the user did not answer stay for the next start.
        self.orphans.clear();
        if let Some(store) = self.store.take() {
            store.close();
        }
    }
}

/// What the user chose in the recovery dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogAction {
    /// Open orphan `i` as the current design.
    Recover(usize),
    /// Delete orphan `i`.
    Discard(usize),
    /// Close the dialog; the work is offered again at the next start.
    Later,
}

/// The "Recover unsaved work" dialog, shown while there are orphans. `can_recover` is
/// false while the open design has unsaved changes of its own, which recovering would
/// replace.
pub fn show_dialog(
    ctx: &egui::Context,
    orphans: &[Orphan],
    can_recover: bool,
) -> Option<DialogAction> {
    if orphans.is_empty() {
        return None;
    }
    let mut action = None;
    let now = SystemTime::now();
    let response = egui::Modal::new(egui::Id::unique("recover_unsaved_work")).show(ctx, |ui| {
        ui.set_width(460.0);
        ui.heading("Recover unsaved work");
        ui.add_space(4.0);
        ui.label(
            "Clone 360 did not close properly last time. Autosave kept these designs with \
             changes that were never saved:",
        );
        ui.add_space(8.0);
        for (i, orphan) in orphans.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(300.0, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(300.0);
                        ui.strong(&orphan.note.name);
                        let source = orphan
                            .note
                            .original
                            .as_deref()
                            .map_or_else(|| "Never saved".to_owned(), |p| p.display().to_string());
                        ui.weak(source);
                        ui.weak(format!("Autosaved {}", orphan.note.age(now)));
                    },
                );
                if ui
                    .add_enabled(can_recover, egui::Button::new("Recover"))
                    .clicked()
                {
                    action = Some(DialogAction::Recover(i));
                }
                if ui.button("Discard").clicked() {
                    action = Some(DialogAction::Discard(i));
                }
            });
            ui.add_space(6.0);
        }
        if !can_recover {
            ui.add_space(4.0);
            ui.weak("Save or close the open design first to recover one of these.");
        }
        ui.add_space(8.0);
        if ui.button("Decide Later").clicked() {
            action = Some(DialogAction::Later);
        }
    });
    if action.is_none() && response.should_close() {
        action = Some(DialogAction::Later);
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("c360-recovery-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn edited() -> Document {
        let mut doc = Document::new();
        doc.add_user_parameter("width", "40 mm", c360_model::Unit::Millimeter, "")
            .unwrap();
        doc
    }

    fn state<'a>(doc: &'a Document, unsaved: bool) -> DesignState<'a> {
        DesignState {
            document: doc,
            unsaved,
            path: Some(Path::new("/designs/bracket.c360")),
            name: "bracket",
        }
    }

    #[test]
    fn a_crashed_session_is_offered_and_recovers_its_design() {
        let dir = temp_dir("crash");
        let doc = edited();
        let mut first = Autosave::new(Some(RecoveryStore::open(&dir).unwrap()), 1);
        assert!(first.orphans().is_empty());
        let t0 = Instant::now();
        // Nothing is written before the interval has passed.
        assert!(first.tick(state(&doc, true), t0).is_some());
        assert!(!first.store().unwrap().design_path().exists());
        first.tick(state(&doc, true), t0 + Duration::from_secs(61));
        first.finish_write();
        assert!(first.store().unwrap().design_path().exists());

        // A second window while the first still runs sees nothing to recover.
        let second = Autosave::new(Some(RecoveryStore::open(&dir).unwrap()), 1);
        assert!(second.orphans().is_empty());
        drop(second);

        // The first one dies without cleaning up.
        first.store.take().unwrap().abandon();

        let mut next = Autosave::new(Some(RecoveryStore::open(&dir).unwrap()), 1);
        assert_eq!(next.orphans().len(), 1);
        let orphan = &next.orphans()[0];
        assert_eq!(orphan.note.name, "bracket");
        assert_eq!(
            orphan.note.original.as_deref(),
            Some(Path::new("/designs/bracket.c360"))
        );
        // Another window starting now does not offer the same work twice.
        let other = Autosave::new(Some(RecoveryStore::open(&dir).unwrap()), 1);
        assert!(other.orphans().is_empty());
        drop(other);

        let file = next.recover(0).unwrap().unwrap();
        // Equal as saved (derived parameter values are not stored).
        assert_eq!(
            serde_json::to_value(&file.data).unwrap(),
            serde_json::to_value(doc.data()).unwrap()
        );
        assert!(next.orphans().is_empty());
        next.close();
        let after = Autosave::new(Some(RecoveryStore::open(&dir).unwrap()), 1);
        assert!(
            after.orphans().is_empty(),
            "recovered work is not offered again"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saving_or_closing_removes_recovery_files() {
        let dir = temp_dir("clean");
        let doc = edited();
        let mut autosave = Autosave::new(Some(RecoveryStore::open(&dir).unwrap()), 1);
        autosave.write_now(state(&doc, true)).unwrap();
        let path = autosave.store().unwrap().design_path();
        assert!(path.exists());
        // The user saved: the design has no unsaved changes any more.
        autosave.tick(state(&doc, false), Instant::now());
        assert!(!path.exists());
        autosave.write_now(state(&doc, true)).unwrap();
        autosave.close();
        assert!(
            std::fs::read_dir(&dir).unwrap().next().is_none(),
            "a clean exit leaves nothing behind"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unchanged_revisions_are_not_rewritten_and_zero_turns_it_off() {
        let dir = temp_dir("rev");
        let mut doc = edited();
        let mut autosave = Autosave::new(Some(RecoveryStore::open(&dir).unwrap()), 1);
        let t0 = Instant::now();
        autosave.tick(state(&doc, true), t0);
        autosave.tick(state(&doc, true), t0 + Duration::from_secs(60));
        autosave.finish_write();
        assert!(
            autosave
                .tick(state(&doc, true), t0 + Duration::from_secs(500))
                .is_none(),
            "nothing new to write"
        );
        doc.add_user_parameter("height", "5 mm", c360_model::Unit::Millimeter, "")
            .unwrap();
        assert!(
            autosave
                .tick(state(&doc, true), t0 + Duration::from_secs(501))
                .is_some()
        );
        autosave.set_minutes(0);
        assert!(
            autosave
                .tick(state(&doc, true), t0 + Duration::from_secs(9999))
                .is_none()
        );
        autosave.close();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn half_written_data_is_dropped_and_discard_deletes() {
        let dir = temp_dir("half");
        std::fs::create_dir_all(&dir).unwrap();
        // A note without its design.
        std::fs::write(dir.join("session-1-1-0.json"), b"{}").unwrap();
        let doc = edited();
        let crashed = RecoveryStore::open(&dir).unwrap();
        let note = RecoveryNote {
            original: None,
            name: "Untitled".into(),
            saved_at: 0,
            app_version: "0.1.0".into(),
        };
        crashed.write(doc.data().clone(), &note).unwrap();
        crashed.abandon();
        let mut autosave = Autosave::new(Some(RecoveryStore::open(&dir).unwrap()), 1);
        assert_eq!(autosave.orphans().len(), 1);
        assert!(!dir.join("session-1-1-0.json").exists());
        autosave.discard(0);
        autosave.close();
        assert!(std::fs::read_dir(&dir).unwrap().next().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ages_and_platform_dirs() {
        let note = RecoveryNote {
            original: None,
            name: String::new(),
            saved_at: 1000,
            app_version: String::new(),
        };
        let at = |s| UNIX_EPOCH + Duration::from_secs(s);
        assert_eq!(note.age(at(1030)), "less than a minute ago");
        assert_eq!(note.age(at(1000 + 300)), "5 minutes ago");
        assert_eq!(note.age(at(1000 + 7300)), "2 hours ago");
        assert_eq!(
            dir_for("linux", Some("/home/ada".into()), None, None),
            Some(PathBuf::from("/home/ada/.local/state/clone-360/recovery"))
        );
        assert_eq!(
            dir_for("windows", None, None, Some("C:/L".into())),
            Some(PathBuf::from("C:/L").join(APP_ID).join("recovery"))
        );
        assert_eq!(dir_for("linux", None, None, None), None);
    }
}
