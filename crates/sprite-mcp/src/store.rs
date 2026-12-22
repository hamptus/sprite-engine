//! Local filesystem-backed sprite store.
//!
//! Each sprite is kept in memory as a `sprite_engine::Session` with up to 100 undo/redo steps,
//! synced atomically to a real `.aseprite` file in `--dir` (or in-place when opened from an
//! existing `.aseprite` path), and backed by a lightweight index and `.spst` snapshots under
//! `<dir>/.sprite-engine/` so sprites survive server restarts.

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use serde::{Deserialize, Serialize};
use sprite_core::codecs::aseprite::{decode_aseprite_with_warnings, encode_aseprite};
use sprite_engine::error::{EngineError, ErrorCode};
use sprite_engine::export::ExportOptions;
use sprite_engine::ops::Op;
use sprite_engine::read::{HistoryListing, ReadInclude, ReadRequest, ReadResult};
use sprite_engine::render::{PreviewOptions, RenderedImage};
use sprite_core::document::Document;
use sprite_engine::session::{
    ApplyResult, CreateSpec, ImportFormat, ImportSpec, PaletteFileFormat, PasteSpec, Session, SpriteSummary,
};
use sprite_engine::UndoRecord;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Maximum undo steps kept per sprite.
pub const HISTORY_LIMIT: usize = 100;
/// Maximum operations per `apply_ops` batch.
pub const MAX_OPS: usize = 1000;
/// Maximum length of an undo label.
pub const MAX_LABEL_CHARS: usize = 256;
/// Maximum decoded size of an inline `data_base64` import (256 KiB).
pub const MAX_INLINE_BYTES: usize = 256 * 1024;
/// Maximum size of a local file import (25 MiB).
pub const MAX_FILE_IMPORT_BYTES: usize = 25 * 1024 * 1024;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Configuration for [`LocalStore`].
#[derive(Debug, Clone)]
pub struct StoreConfig {
    /// Directory where created `.aseprite` files and `.sprite-engine/` metadata live.
    pub dir: PathBuf,
    /// Directory where exported files (PNG, GIF, sheet, SVG, `.aseprite`) are written.
    pub exports_dir: PathBuf,
}

impl StoreConfig {
    /// Builds a config rooted at `dir`, with exports under `<dir>/exports` unless overridden.
    pub fn new(dir: PathBuf, exports_dir: Option<PathBuf>) -> Self {
        let exports_dir = exports_dir.unwrap_or_else(|| dir.join("exports"));
        Self { dir, exports_dir }
    }
}

/// File metadata fingerprint used to detect external edits to `.aseprite` files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct FileFingerprint {
    len: u64,
    mtime_nanos: u128,
}

/// Persisted metadata for one sprite in `<dir>/.sprite-engine/index.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedEntry {
    sprite_id: String,
    name: String,
    aseprite_path: PathBuf,
    owned_file: bool,
    width: u32,
    height: u32,
    frames: usize,
    layers: usize,
    created_at_ms: u64,
    last_used_at_ms: u64,
    last_fingerprint: Option<FileFingerprint>,
}

/// Persisted index file.
#[derive(Debug, Default, Serialize, Deserialize)]
struct PersistedIndex {
    sprites: Vec<PersistedEntry>,
}

/// One undo/redo step in memory.
struct HistoryStep {
    label: String,
    undo: Option<UndoRecord>,
    redo: Option<UndoRecord>,
}

/// Live in-memory sprite entry.
struct LiveSprite {
    meta: PersistedEntry,
    session: Option<Session>,
    history: Vec<HistoryStep>,
    /// Number of applied steps in `history` (0..=history.len()).
    cursor: usize,
}

/// Public sprite list entry (`list_sprites` entry with the file `path`).
#[derive(Debug, Clone, Serialize)]
pub struct SpriteListEntry {
    pub sprite_id: String,
    pub name: String,
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub frames: usize,
    pub layers: usize,
    pub created_at: String,
    pub last_used_at: String,
}

/// Result of `create_sprite`.
pub struct CreatedSprite {
    pub sprite_id: String,
    pub path: PathBuf,
    pub summary: SpriteSummary,
}

/// Result of `import_file`.
pub struct ImportedSprite {
    pub sprite_id: String,
    pub path: PathBuf,
    pub summary: SpriteSummary,
    pub warnings: Vec<String>,
    pub palette_replaced: bool,
    pub reloaded_from_disk: bool,
    /// The edit result when the source was added to an existing sprite as a layer.
    pub pasted: Option<ApplyResult>,
}

/// What `import_file` was asked to bring in, and where.
#[derive(Debug, Default)]
pub struct ImportRequest<'a> {
    /// A local file to read.
    pub path: Option<&'a str>,
    /// The file inline, in base64.
    pub data_base64: Option<&'a str>,
    /// Another sprite to copy in as a layer, in place of a file.
    pub from_sprite_id: Option<&'a str>,
    /// How to read the file; `None` detects the format.
    pub spec: Option<ImportSpec>,
    /// Set when the file is a palette that replaces the palette of `sprite_id`.
    pub palette_format: Option<PaletteFileFormat>,
    /// An existing sprite that receives the source as a new layer or a new palette.
    pub sprite_id: Option<&'a str>,
    /// Where the new layer goes in `sprite_id`.
    pub as_layer: Option<PasteSpec>,
}

/// Result of `apply_ops`.
pub struct ApplyOutcome {
    pub result: ApplyResult,
    pub path: PathBuf,
    pub preview: Option<RenderedImage>,
    pub preview_error: Option<EngineError>,
    pub reloaded_from_disk: bool,
}

/// Result of `apply_ops` with `dry_run: true` (nothing persisted or pushed to undo history).
pub struct DryRunOutcome {
    pub result: ApplyResult,
    pub path: PathBuf,
    pub preview: Option<RenderedImage>,
    pub clean_preview: Option<RenderedImage>,
    pub preview_error: Option<EngineError>,
    pub bounds: Vec<(String, [i32; 4])>,
    pub lint: Option<sprite_engine::lint::LintReport>,
    pub reloaded_from_disk: bool,
}

/// Result of `undo` or `redo` (one or more steps).
pub struct MultiUndoOutcome {
    pub labels: Vec<String>,
    pub reason: Option<&'static str>,
    pub summary: SpriteSummary,
    pub undo_depth: usize,
    pub redo_depth: usize,
    pub reloaded_from_disk: bool,
}

/// Result of `undo` or `redo`.
pub struct UndoOutcome {
    pub changed: bool,
    pub reason: Option<&'static str>,
    pub label: Option<String>,
    pub summary: SpriteSummary,
    pub reloaded_from_disk: bool,
}

/// One exported file written to disk.
#[derive(Debug, Clone, Serialize)]
pub struct LocalExportFile {
    pub name: String,
    pub mime: String,
    pub size: usize,
    pub path: PathBuf,
    /// A different file of this name was in the exports folder and was replaced.
    pub replaced: bool,
}

/// Structured error for store-level codes that sit alongside engine error codes.
#[derive(Debug, Clone)]
pub struct StoreError {
    pub code: String,
    pub message: String,
    pub op_index: Option<usize>,
    pub details: Option<serde_json::Value>,
}

impl StoreError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            op_index: None,
            details: None,
        }
    }

    pub fn sprite_not_found(message: impl Into<String>) -> Self {
        Self::new("sprite_not_found", message)
    }

    pub fn invalid_input(message: impl Into<String>) -> Self {
        Self::new("invalid_input", message)
    }

    pub fn limit_exceeded(message: impl Into<String>, details: serde_json::Value) -> Self {
        Self {
            code: "limit_exceeded".into(),
            message: message.into(),
            op_index: None,
            details: Some(details),
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new("internal", message)
    }

    pub fn to_json(&self) -> serde_json::Value {
        let mut obj = serde_json::Map::new();
        obj.insert("code".into(), serde_json::Value::String(self.code.clone()));
        obj.insert(
            "message".into(),
            serde_json::Value::String(self.message.clone()),
        );
        if let Some(i) = self.op_index {
            obj.insert("op_index".into(), serde_json::Value::from(i));
        }
        if let Some(ref d) = self.details {
            obj.insert("details".into(), d.clone());
        }
        serde_json::Value::Object(obj)
    }
}

impl From<EngineError> for StoreError {
    fn from(err: EngineError) -> Self {
        let code = match err.code {
            ErrorCode::InvalidInput => "invalid_input",
            ErrorCode::LayerNotFound => "layer_not_found",
            ErrorCode::LayerAmbiguous => "layer_ambiguous",
            ErrorCode::FrameOutOfRange => "frame_out_of_range",
            ErrorCode::TagNotFound => "tag_not_found",
            ErrorCode::LimitExceeded => "limit_exceeded",
            ErrorCode::IncompatibleLayer => "incompatible_layer",
            ErrorCode::NoSelection => "no_selection",
            ErrorCode::DecodeFailed => "decode_failed",
            ErrorCode::HistoryEmpty => "history_empty",
            ErrorCode::Internal => "internal",
        };
        Self {
            code: code.into(),
            message: err.message,
            op_index: err.op_index,
            details: err.details,
        }
    }
}

/// Manages local sprites, disk sync, undo history, and exports.
pub struct LocalStore {
    config: StoreConfig,
    sprites: HashMap<String, LiveSprite>,
    /// Sprites this process deleted, so a merge with the index on disk does not bring them back.
    deleted: HashSet<String>,
    /// Each sprite's index entry as this process last read or wrote it, to tell its own changes
    /// from those of another server on the same folder.
    synced: RefCell<HashMap<String, serde_json::Value>>,
    /// Per-sprite cached `pixels_grid` legend entries (session-scoped) so iterative batches can
    /// omit repeating unchanged character-to-color mappings.
    legends: HashMap<String, serde_json::Map<String, serde_json::Value>>,
}

impl LocalStore {
    /// Opens (or initializes) a store at `config.dir`.
    pub fn open(config: StoreConfig) -> Result<Self, StoreError> {
        let abs_dir = absolutize(&config.dir)?;
        let abs_exports = absolutize(&config.exports_dir)?;
        let config = StoreConfig {
            dir: abs_dir,
            exports_dir: abs_exports,
        };
        let mut store = Self {
            config,
            sprites: HashMap::new(),
            deleted: HashSet::new(),
            synced: RefCell::new(HashMap::new()),
            legends: HashMap::new(),
        };
        if let Err(err) = store.load_index() {
            // An index that cannot be read is set aside, so the server still starts. The
            // .aseprite files stay where they are and can be imported again.
            let path = store.index_path();
            let aside = path.with_extension(format!("json.unreadable-{}", now_ms()));
            fs::rename(&path, &aside).map_err(|_| err.clone())?;
            eprintln!(
                "sprite-mcp: {}. The index was moved to {} and a new one started; import your .aseprite files again to list them.",
                err.message,
                aside.display()
            );
        }
        Ok(store)
    }

    pub fn dir(&self) -> &Path {
        &self.config.dir
    }

    pub fn exports_dir(&self) -> &Path {
        &self.config.exports_dir
    }

    fn state_dir(&self) -> PathBuf {
        self.config.dir.join(".sprite-engine")
    }

    fn snapshots_dir(&self) -> PathBuf {
        self.state_dir().join("sprites")
    }

    fn index_path(&self) -> PathBuf {
        self.state_dir().join("index.json")
    }

    fn snapshot_path(&self, sprite_id: &str) -> PathBuf {
        self.snapshots_dir().join(format!("{sprite_id}.spst"))
    }

    /// The entries of the index file on disk; `None` when there is no file yet.
    fn read_index_file(&self) -> Result<Option<Vec<PersistedEntry>>, StoreError> {
        let path = self.index_path();
        if !path.exists() {
            return Ok(None);
        }
        let text = fs::read_to_string(&path)
            .map_err(|e| StoreError::internal(format!("Could not read {}: {e}", path.display())))?;
        let index: PersistedIndex = serde_json::from_str(&text)
            .map_err(|e| StoreError::internal(format!("Could not parse {}: {e}", path.display())))?;
        Ok(Some(index.sprites))
    }

    /// Brings this process in line with the index on disk, which other servers on the same
    /// folder also write: sprites they created appear, sprites they deleted go away, and their
    /// newer listing data replaces ours for sprites this process has not loaded.
    fn load_index(&mut self) -> Result<(), StoreError> {
        let Some(disk) = self.read_index_file()? else {
            return Ok(());
        };
        let on_disk: HashMap<String, PersistedEntry> = disk.into_iter().map(|e| (e.sprite_id.clone(), e)).collect();
        let mut synced = self.synced.borrow_mut();
        // A sprite that was in the index and is not any more was deleted by another server.
        let gone: Vec<String> =
            self.sprites.keys().filter(|id| synced.contains_key(*id) && !on_disk.contains_key(*id)).cloned().collect();
        for id in gone {
            self.sprites.remove(&id);
            synced.remove(&id);
        }
        for (id, entry) in on_disk {
            if self.deleted.contains(&id) {
                continue;
            }
            match self.sprites.get_mut(&id) {
                None => {
                    synced.insert(id.clone(), entry_json(&entry));
                    self.sprites.insert(id, LiveSprite { meta: entry, session: None, history: Vec::new(), cursor: 0 });
                }
                Some(live) => {
                    if live.session.is_none() && synced.get(&id) == Some(&entry_json(&live.meta)) {
                        synced.insert(id, entry_json(&entry));
                        live.meta = entry;
                    }
                }
            }
        }
        Ok(())
    }

    /// Writes the index. Several servers may share one folder (two agent sessions in one
    /// project), so the write starts from the file on disk, under a lock, and changes only the
    /// entries this process created, changed, or deleted.
    fn save_index(&self) -> Result<(), StoreError> {
        fs::create_dir_all(self.state_dir())
            .map_err(|e| StoreError::internal(format!("Could not create state dir: {e}")))?;
        let lock = self.state_dir().join("index.lock");
        let mut held = false;
        for _ in 0..200 {
            match fs::OpenOptions::new().write(true).create_new(true).open(&lock) {
                Ok(_) => {
                    held = true;
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    // A lock left by a server that died is taken over after a few seconds.
                    let age = fs::metadata(&lock)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| SystemTime::now().duration_since(t).ok())
                        .unwrap_or_default();
                    if age > Duration::from_secs(5) {
                        let _ = fs::remove_file(&lock);
                    } else {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }
                // The lock cannot be made (a read-only folder): the write below reports that.
                Err(_) => break,
            }
        }
        let result = (|| {
            let mut synced = self.synced.borrow_mut();
            // No readable index on disk means there is nothing to merge with.
            let disk = self.read_index_file().ok().flatten();
            let mut out: HashMap<String, PersistedEntry> = disk
                .iter()
                .flatten()
                .filter(|e| !self.deleted.contains(&e.sprite_id))
                .map(|e| (e.sprite_id.clone(), e.clone()))
                .collect();
            let mut wrote = Vec::new();
            for (id, live) in &self.sprites {
                let ours = entry_json(&live.meta);
                let known = synced.get(id);
                if disk.is_some() && known.is_some() && !out.contains_key(id) {
                    // It was in the index and another server deleted it since.
                    continue;
                }
                // A read only moves the last-used time. That alone must not write this server's
                // copy of the entry over one another server has changed since.
                if let (Some(k), Some(theirs)) = (known, out.get_mut(id)) {
                    if k != &ours && sans_last_used(k) == sans_last_used(&ours) {
                        theirs.last_used_at_ms = theirs.last_used_at_ms.max(live.meta.last_used_at_ms);
                        continue;
                    }
                }
                if known != Some(&ours) || !out.contains_key(id) {
                    out.insert(id.clone(), live.meta.clone());
                    wrote.push((id.clone(), ours));
                }
            }
            let mut entries: Vec<PersistedEntry> = out.into_values().collect();
            entries.sort_by(|a, b| a.sprite_id.cmp(&b.sprite_id));
            let index = PersistedIndex { sprites: entries };
            let bytes = serde_json::to_vec_pretty(&index)
                .map_err(|e| StoreError::internal(format!("Could not serialize index: {e}")))?;
            write_atomic(&self.index_path(), &bytes)?;
            synced.extend(wrote);
            Ok(())
        })();
        if held {
            let _ = fs::remove_file(&lock);
        }
        result
    }

    /// Creates a new sprite and writes its `.aseprite` file to `--dir`.
    pub fn create_sprite(&mut self, spec: &CreateSpec) -> Result<CreatedSprite, StoreError> {
        let session = Session::create(spec)?;
        let summary = session.summary();
        let sprite_id = new_sprite_id();
        let name = spec
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Sprite")
            .to_owned();
        let aseprite_path = self.allocate_aseprite_path(&name, &sprite_id);
        let now = now_ms();

        let fingerprint = write_aseprite_file(&aseprite_path, &session)?;
        self.write_snapshot(&sprite_id, &session)?;

        let meta = PersistedEntry {
            sprite_id: sprite_id.clone(),
            name,
            aseprite_path: aseprite_path.clone(),
            owned_file: true,
            width: summary.width,
            height: summary.height,
            frames: summary.frames,
            layers: summary.layers.len(),
            created_at_ms: now,
            last_used_at_ms: now,
            last_fingerprint: Some(fingerprint),
        };
        self.sprites.insert(
            sprite_id.clone(),
            LiveSprite {
                meta,
                session: Some(session),
                history: Vec::new(),
                cursor: 0,
            },
        );
        self.save_index()?;

        Ok(CreatedSprite {
            sprite_id,
            path: aseprite_path,
            summary,
        })
    }

    /// Brings in a file or another sprite. Without `sprite_id` it creates a new sprite. With
    /// `sprite_id` it changes that sprite as one undo step: a palette format replaces its palette,
    /// and anything else is added as a new top layer placed by `as_layer`.
    pub fn import_file(&mut self, request: ImportRequest<'_>) -> Result<ImportedSprite, StoreError> {
        let ImportRequest { path, data_base64, from_sprite_id, spec, palette_format, sprite_id: target_sprite_id, as_layer } =
            request;
        let sources = [path, data_base64, from_sprite_id].iter().filter(|s| s.is_some()).count();
        if sources != 1 {
            return Err(StoreError::invalid_input(
                "Give exactly one source: path (a local file path), data_base64, or from_sprite_id (another sprite).",
            ));
        }
        if as_layer.is_some() && target_sprite_id.is_none() {
            return Err(StoreError::invalid_input(
                "as_layer places the source as a new layer of an existing sprite; give that sprite as sprite_id, or leave as_layer out to create a new sprite.",
            ));
        }
        if as_layer.is_some() && palette_format.is_some() {
            return Err(StoreError::invalid_input(
                "as_layer cannot be used with a palette format; a palette file only replaces the palette.",
            ));
        }

        if let Some(source_id) = from_sprite_id {
            let Some(target) = target_sprite_id else {
                return Err(StoreError::invalid_input(
                    "from_sprite_id copies another sprite in as a new layer; give the sprite that receives it as sprite_id.",
                ));
            };
            if source_id == target {
                return Err(StoreError::invalid_input(
                    "from_sprite_id and sprite_id are the same sprite; to copy within one sprite use duplicate_layer or copy_to in apply_ops.",
                ));
            }
            if spec.is_some() || palette_format.is_some() {
                return Err(StoreError::invalid_input("spec describes a file; leave it out with from_sprite_id."));
            }
            let (source, source_reloaded) = {
                let (entry, reloaded) = self.load_and_sync_entry(source_id)?;
                (entry.session.as_ref().expect("loaded").document().clone(), reloaded)
            };
            if source_reloaded {
                self.persist_after_reload(source_id)?;
            }
            return self.paste_into(target, &source, &as_layer.unwrap_or_default(), Vec::new());
        }

        let spec = spec.unwrap_or_default();
        let (bytes, source_path) = match (path, data_base64) {
            (Some(p), _) => {
                let abs = absolutize(Path::new(p))?;
                // One spelling per file, so the same file is not opened as two sprites.
                let abs = fs::canonicalize(&abs).unwrap_or(abs);
                let meta = fs::metadata(&abs).map_err(|e| {
                    StoreError::invalid_input(format!(
                        "Could not read file \"{}\": {e}",
                        abs.display()
                    ))
                })?;
                if !meta.is_file() {
                    return Err(StoreError::invalid_input(format!(
                        "Path \"{}\" is not a regular file.",
                        abs.display()
                    )));
                }
                if meta.len() as usize > MAX_FILE_IMPORT_BYTES {
                    return Err(StoreError::limit_exceeded(
                        format!(
                            "File \"{}\" is {} bytes; maximum import size is {} bytes (25 MiB).",
                            abs.display(),
                            meta.len(),
                            MAX_FILE_IMPORT_BYTES
                        ),
                        serde_json::json!({ "what": "request size", "max_bytes": MAX_FILE_IMPORT_BYTES }),
                    ));
                }
                let data = fs::read(&abs).map_err(|e| {
                    StoreError::invalid_input(format!(
                        "Could not read file \"{}\": {e}",
                        abs.display()
                    ))
                })?;
                (data, Some(abs))
            }
            (None, Some(b64)) => (decode_inline_base64(b64)?, None),
            (None, None) => unreachable!("one source was checked above"),
        };

        if let Some(pfmt) = palette_format {
            let sprite_id = target_sprite_id.ok_or_else(|| {
                StoreError::invalid_input(
                    "Palette import formats (palette_gpl, palette_pal, palette_hex) require sprite_id.",
                )
            })?;
            let (reloaded, summary, ase_path) = {
                let (entry, reloaded) = self.load_and_sync_entry(sprite_id)?;
                let session = entry.session.as_mut().expect("loaded");
                let (result, record) = session.apply_palette_file(&bytes, pfmt)?;
                let fp = write_or_revert(&entry.meta.aseprite_path, session, &record)?;
                push_history(&mut entry.history, &mut entry.cursor, "import palette".into(), record);
                let snap_bytes = session.save()?;
                update_meta_after_edit(&mut entry.meta, &result.summary, fp);
                let ase_path = entry.meta.aseprite_path.clone();
                (reloaded, (result.summary, snap_bytes), ase_path)
            };
            write_atomic(&self.snapshot_path(sprite_id), &summary.1)?;
            self.save_index()?;
            return Ok(ImportedSprite {
                sprite_id: sprite_id.to_owned(),
                path: ase_path,
                summary: summary.0,
                warnings: Vec::new(),
                palette_replaced: true,
                reloaded_from_disk: reloaded,
                pasted: None,
            });
        }

        let mut spec = spec;
        if spec.filename.is_empty() {
            if let Some(ref sp) = source_path {
                if let Some(fname) = sp.file_name().and_then(|s| s.to_str()) {
                    spec.filename = fname.to_owned();
                }
            }
        }

        let is_in_place_aseprite = source_path.as_ref().is_some_and(|p| {
            matches!(spec.format, ImportFormat::Auto | ImportFormat::Aseprite)
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("aseprite") || e.eq_ignore_ascii_case("ase"))
        });

        if is_in_place_aseprite && target_sprite_id.is_none() {
            let _ = self.load_index();
            let open = self.sprites.iter().find(|(_, s)| Some(&s.meta.aseprite_path) == source_path.as_ref() || fs::canonicalize(&s.meta.aseprite_path).ok().as_ref() == source_path.as_ref()).map(|(id, _)| id.clone());
            if let Some(sprite_id) = open {
                let (summary, path, reloaded) = {
                    let (entry, reloaded) = self.load_and_sync_entry(&sprite_id)?;
                    (entry.session.as_ref().expect("loaded").summary(), entry.meta.aseprite_path.clone(), reloaded)
                };
                if reloaded {
                    self.persist_after_reload(&sprite_id)?;
                }
                return Ok(ImportedSprite {
                    sprite_id,
                    path,
                    summary,
                    warnings: vec!["This file is already open as this sprite, so no second sprite was created.".into()],
                    palette_replaced: false,
                    reloaded_from_disk: reloaded,
                    pasted: None,
                });
            }
        }
        let (session, warnings) = Session::import(&bytes, &spec)?;
        if let Some(target) = target_sprite_id {
            return self.paste_into(target, session.document(), &as_layer.unwrap_or_default(), warnings);
        }
        let summary = session.summary();
        let sprite_id = new_sprite_id();
        let name = session.document().name.clone();

        let (aseprite_path, owned_file, fingerprint) = if is_in_place_aseprite {
            let p = source_path.expect("checked");
            let fp = file_fingerprint(&p)?;
            (p, false, fp)
        } else {
            let p = self.allocate_aseprite_path(&name, &sprite_id);
            let fp = write_aseprite_file(&p, &session)?;
            (p, true, fp)
        };

        self.write_snapshot(&sprite_id, &session)?;
        let now = now_ms();
        let meta = PersistedEntry {
            sprite_id: sprite_id.clone(),
            name,
            aseprite_path: aseprite_path.clone(),
            owned_file,
            width: summary.width,
            height: summary.height,
            frames: summary.frames,
            layers: summary.layers.len(),
            created_at_ms: now,
            last_used_at_ms: now,
            last_fingerprint: Some(fingerprint),
        };
        self.sprites.insert(
            sprite_id.clone(),
            LiveSprite {
                meta,
                session: Some(session),
                history: Vec::new(),
                cursor: 0,
            },
        );
        self.save_index()?;

        Ok(ImportedSprite {
            sprite_id,
            path: aseprite_path,
            summary,
            warnings,
            palette_replaced: false,
            reloaded_from_disk: false,
            pasted: None,
        })
    }

    /// Adds `source` to an existing sprite as a new top layer, as one undo step, and saves it.
    fn paste_into(
        &mut self,
        sprite_id: &str,
        source: &Document,
        place: &PasteSpec,
        warnings: Vec<String>,
    ) -> Result<ImportedSprite, StoreError> {
        let (result, path, snap_bytes, reloaded) = {
            let (entry, reloaded) = self.load_and_sync_entry(sprite_id)?;
            let session = entry.session.as_mut().expect("loaded");
            let (result, record) = session.paste(source, place)?;
            let label = record.label.clone();
            let fp = write_or_revert(&entry.meta.aseprite_path, session, &record)?;
            push_history(&mut entry.history, &mut entry.cursor, label, record);
            let snap_bytes = session.save()?;
            update_meta_after_edit(&mut entry.meta, &result.summary, fp);
            (result, entry.meta.aseprite_path.clone(), snap_bytes, reloaded)
        };
        write_atomic(&self.snapshot_path(sprite_id), &snap_bytes)?;
        self.save_index()?;
        Ok(ImportedSprite {
            sprite_id: sprite_id.to_owned(),
            path,
            summary: result.summary.clone(),
            warnings,
            palette_replaced: false,
            reloaded_from_disk: reloaded,
            pasted: Some(result),
        })
    }

    /// Returns opaque bounding boxes `[min_x, min_y, max_x, max_y]` on frame 0 for every non-empty
    /// visible image layer (bottom to top), followed by `"composite"` if any opaque pixel exists.
    pub fn layer_bounds_frame0(&mut self, sprite_id: &str) -> Result<Vec<(String, [i32; 4])>, StoreError> {
        let (entry, _) = self.load_and_sync_entry(sprite_id)?;
        let session = entry.session.as_ref().expect("loaded");
        let doc = session.document();
        let mut out = Vec::new();
        for layer in doc.layers() {
            if !layer.visible || layer.kind != sprite_core::document::LayerKind::Image {
                continue;
            }
            let Ok(Some(buf)) = doc.cel_image_buffer(layer.id, 0) else {
                continue;
            };
            let (ox, oy) = doc.cel(layer.id, 0).map_or((0, 0), |c| (c.x, c.y));
            if let Some(bb) = opaque_bounds(buf, ox, oy) {
                out.push((layer.name.clone(), bb));
            }
        }
        let comp = doc.composite_frame(0, false);
        if let Some(bb) = opaque_bounds(&comp, 0, 0) {
            out.push(("composite".to_owned(), bb));
        }
        Ok(out)
    }

    /// Returns the name of the topmost visible image layer with a non-transparent pixel at `(x, y)` on `frame`.
    pub fn topmost_layer_at(&mut self, sprite_id: &str, frame: usize, x: i32, y: i32) -> Option<String> {
        let (entry, _) = self.load_and_sync_entry(sprite_id).ok()?;
        let session = entry.session.as_ref()?;
        let doc = session.document();
        for layer in doc.layers().iter().rev() {
            if !layer.visible || layer.kind != sprite_core::document::LayerKind::Image {
                continue;
            }
            let Ok(Some(buf)) = doc.cel_image_buffer(layer.id, frame) else {
                continue;
            };
            let (ox, oy) = doc.cel(layer.id, frame).map_or((0, 0), |c| (c.x, c.y));
            let lx = x - ox;
            let ly = y - oy;
            if lx >= 0 && ly >= 0 && lx < buf.width() as i32 && ly < buf.height() as i32 {
                if buf.get_pixel(lx, ly).a != 0 {
                    return Some(layer.name.clone());
                }
            }
        }
        None
    }

    /// Returns `(undo_available, redo_available)` for `sprite_id`.
    pub fn history_depth(&self, sprite_id: &str) -> (usize, usize) {
        self.sprites
            .get(sprite_id)
            .map(|e| (e.cursor, e.history.len().saturating_sub(e.cursor)))
            .unwrap_or((0, 0))
    }

    /// Simulates an atomic batch of operations on an in-memory clone without mutating the sprite,
    /// `.aseprite` file, or undo history.
    pub fn dry_run_ops(
        &mut self,
        sprite_id: &str,
        ops: &[Op],
        label: Option<&str>,
        preview: Option<&PreviewOptions>,
        clean_preview: Option<&PreviewOptions>,
    ) -> Result<DryRunOutcome, StoreError> {
        if ops.is_empty() {
            return Err(StoreError::invalid_input(
                "ops must hold at least one operation.",
            ));
        }
        if ops.len() > MAX_OPS {
            return Err(StoreError::invalid_input(format!(
                "ops may hold at most {MAX_OPS} operations; split the work into several batches."
            )));
        }
        if let Some(l) = label {
            if l.chars().count() > MAX_LABEL_CHARS {
                return Err(StoreError::invalid_input(format!(
                    "label may be at most {MAX_LABEL_CHARS} characters."
                )));
            }
        }

        let (entry, reloaded) = self.load_and_sync_entry(sprite_id)?;
        let path = entry.meta.aseprite_path.clone();
        let snap = entry.session.as_ref().expect("loaded").save()?;
        let mut clone = Session::load(&snap)?;
        let (result, _record) = clone.apply(ops, label)?;

        let doc = clone.document();
        let mut bounds = Vec::new();
        for layer in doc.layers() {
            if !layer.visible || layer.kind != sprite_core::document::LayerKind::Image {
                continue;
            }
            let Ok(Some(buf)) = doc.cel_image_buffer(layer.id, 0) else {
                continue;
            };
            let (ox, oy) = doc.cel(layer.id, 0).map_or((0, 0), |c| (c.x, c.y));
            if let Some(bb) = opaque_bounds(buf, ox, oy) {
                bounds.push((layer.name.clone(), bb));
            }
        }
        let comp = doc.composite_frame(0, false);
        if let Some(bb) = opaque_bounds(&comp, 0, 0) {
            bounds.push(("composite".to_owned(), bb));
        }

        let (rendered, preview_err) = match preview {
            Some(opts) => match clone.render(opts) {
                Ok(img) => (Some(img), None),
                Err(e) => (None, Some(e)),
            },
            None => (None, None),
        };
        let clean_rendered = match clean_preview {
            Some(opts) => clone.render(opts).ok(),
            None => None,
        };
        let lint = clone
            .read(&ReadRequest {
                include: vec![ReadInclude::Lint],
                pixels: None,
            })
            .ok()
            .and_then(|r| r.lint);

        Ok(DryRunOutcome {
            result,
            path,
            preview: rendered,
            clean_preview: clean_rendered,
            preview_error: preview_err,
            bounds,
            lint,
            reloaded_from_disk: reloaded,
        })
    }

    /// Applies an atomic batch of operations as one undo step, syncing the `.aseprite` file and
    /// optionally rendering a preview.
    pub fn apply_ops(
        &mut self,
        sprite_id: &str,
        ops: &[Op],
        label: Option<&str>,
        preview: Option<&PreviewOptions>,
    ) -> Result<ApplyOutcome, StoreError> {
        if ops.is_empty() {
            return Err(StoreError::invalid_input(
                "ops must hold at least one operation.",
            ));
        }
        if ops.len() > MAX_OPS {
            return Err(StoreError::invalid_input(format!(
                "ops may hold at most {MAX_OPS} operations; split the work into several batches."
            )));
        }
        if let Some(l) = label {
            if l.chars().count() > MAX_LABEL_CHARS {
                return Err(StoreError::invalid_input(format!(
                    "label may be at most {MAX_LABEL_CHARS} characters."
                )));
            }
        }

        let (result, ase_path, rendered, preview_err, snap_bytes, reloaded) = {
            let (entry, reloaded) = self.load_and_sync_entry(sprite_id)?;
            let session = entry.session.as_mut().expect("loaded");
            let (result, record) = session.apply(ops, label)?;
            let step_label = record.label.clone();
            let fp = write_or_revert(&entry.meta.aseprite_path, session, &record)?;
            push_history(&mut entry.history, &mut entry.cursor, step_label, record);

            let snap_bytes = session.save()?;
            update_meta_after_edit(&mut entry.meta, &result.summary, fp);

            let (rendered, preview_err) = match preview {
                Some(opts) => match session.render(opts) {
                    Ok(img) => (Some(img), None),
                    Err(e) => (None, Some(e)),
                },
                None => (None, None),
            };
            (
                result,
                entry.meta.aseprite_path.clone(),
                rendered,
                preview_err,
                snap_bytes,
                reloaded,
            )
        };

        write_atomic(&self.snapshot_path(sprite_id), &snap_bytes)?;
        self.save_index()?;

        Ok(ApplyOutcome {
            result,
            path: ase_path,
            preview: rendered,
            preview_error: preview_err,
            reloaded_from_disk: reloaded,
        })
    }

    /// Renders a PNG preview of a sprite.
    pub fn render_preview(
        &mut self,
        sprite_id: &str,
        opts: &PreviewOptions,
    ) -> Result<(RenderedImage, SpriteSummary, bool), StoreError> {
        let (img, summary, reloaded) = {
            let (entry, reloaded) = self.load_and_sync_entry(sprite_id)?;
            let session = entry.session.as_ref().expect("loaded");
            let img = session.render(opts)?;
            let summary = session.summary();
            entry.meta.last_used_at_ms = now_ms();
            (img, summary, reloaded)
        };
        if reloaded {
            self.persist_after_reload(sprite_id)?;
        }
        Ok((img, summary, reloaded))
    }

    /// Reads structure, palette, pixel region, and/or undo history.
    pub fn read_sprite(
        &mut self,
        sprite_id: &str,
        req: &ReadRequest,
    ) -> Result<(ReadResult, bool), StoreError> {
        let (result, reloaded) = {
            let (entry, reloaded) = self.load_and_sync_entry(sprite_id)?;
            let session = entry.session.as_ref().expect("loaded");
            let mut result = session.read(req)?;
            if req.include.contains(&ReadInclude::History) {
                result.history = Some(history_listing(entry));
            }
            entry.meta.last_used_at_ms = now_ms();
            (result, reloaded)
        };
        if reloaded {
            self.persist_after_reload(sprite_id)?;
        }
        Ok((result, reloaded))
    }

    /// Undoes the newest step.
    pub fn undo(&mut self, sprite_id: &str) -> Result<UndoOutcome, StoreError> {
        let (outcome, snap_bytes) = {
            let (entry, reloaded) = self.load_and_sync_entry(sprite_id)?;
            if entry.cursor == 0 {
                let summary = entry.session.as_ref().expect("loaded").summary();
                return Ok(UndoOutcome {
                    changed: false,
                    reason: Some("history_empty"),
                    label: None,
                    summary,
                    reloaded_from_disk: reloaded,
                });
            }
            let idx = entry.cursor - 1;
            let record = entry.history[idx]
                .undo
                .as_ref()
                .ok_or_else(|| StoreError::internal("Stored undo record is missing"))?;
            let session = entry.session.as_mut().expect("loaded");
            let inverse = session.revert(record)?;
            let fp = write_or_revert(&entry.meta.aseprite_path, session, &inverse)?;
            let label = entry.history[idx].label.clone();
            entry.history[idx].undo = None;
            entry.history[idx].redo = Some(inverse);
            entry.cursor = idx;

            let summary = session.summary();
            let snap_bytes = session.save()?;
            update_meta_after_edit(&mut entry.meta, &summary, fp);

            (
                UndoOutcome {
                    changed: true,
                    reason: None,
                    label: Some(label),
                    summary,
                    reloaded_from_disk: reloaded,
                },
                Some(snap_bytes),
            )
        };

        if let Some(bytes) = snap_bytes {
            write_atomic(&self.snapshot_path(sprite_id), &bytes)?;
            self.save_index()?;
        }
        Ok(outcome)
    }

    /// Redoes the most recently undone step.
    pub fn redo(&mut self, sprite_id: &str) -> Result<UndoOutcome, StoreError> {
        let (outcome, snap_bytes) = {
            let (entry, reloaded) = self.load_and_sync_entry(sprite_id)?;
            if entry.cursor >= entry.history.len() {
                let summary = entry.session.as_ref().expect("loaded").summary();
                return Ok(UndoOutcome {
                    changed: false,
                    reason: Some("nothing_to_redo"),
                    label: None,
                    summary,
                    reloaded_from_disk: reloaded,
                });
            }
            let idx = entry.cursor;
            let record = entry.history[idx]
                .redo
                .as_ref()
                .ok_or_else(|| StoreError::internal("Stored redo record is missing"))?;
            let session = entry.session.as_mut().expect("loaded");
            let inverse = session.revert(record)?;
            let fp = write_or_revert(&entry.meta.aseprite_path, session, &inverse)?;
            let label = entry.history[idx].label.clone();
            entry.history[idx].redo = None;
            entry.history[idx].undo = Some(inverse);
            entry.cursor = idx + 1;

            let summary = session.summary();
            let snap_bytes = session.save()?;
            update_meta_after_edit(&mut entry.meta, &summary, fp);

            (
                UndoOutcome {
                    changed: true,
                    reason: None,
                    label: Some(label),
                    summary,
                    reloaded_from_disk: reloaded,
                },
                Some(snap_bytes),
            )
        };

        if let Some(bytes) = snap_bytes {
            write_atomic(&self.snapshot_path(sprite_id), &bytes)?;
            self.save_index()?;
        }
        Ok(outcome)
    }

    /// Undoes up to `steps` newest steps in one call (clamped to available history).
    pub fn undo_steps(&mut self, sprite_id: &str, steps: usize) -> Result<MultiUndoOutcome, StoreError> {
        let mut labels = Vec::new();
        let mut reloaded_any = false;
        let mut last_reason = None;
        let mut last_summary = None;
        for _ in 0..steps.max(1) {
            let out = self.undo(sprite_id)?;
            reloaded_any |= out.reloaded_from_disk;
            last_summary = Some(out.summary);
            if out.changed {
                labels.push(out.label.unwrap_or_default());
            } else {
                last_reason = out.reason;
                break;
            }
        }
        let (undo_depth, redo_depth) = self.history_depth(sprite_id);
        Ok(MultiUndoOutcome {
            labels,
            reason: last_reason,
            summary: last_summary.expect("at least one iteration"),
            undo_depth,
            redo_depth,
            reloaded_from_disk: reloaded_any,
        })
    }

    /// Redoes up to `steps` most recently undone steps in one call.
    pub fn redo_steps(&mut self, sprite_id: &str, steps: usize) -> Result<MultiUndoOutcome, StoreError> {
        let mut labels = Vec::new();
        let mut reloaded_any = false;
        let mut last_reason = None;
        let mut last_summary = None;
        for _ in 0..steps.max(1) {
            let out = self.redo(sprite_id)?;
            reloaded_any |= out.reloaded_from_disk;
            last_summary = Some(out.summary);
            if out.changed {
                labels.push(out.label.unwrap_or_default());
            } else {
                last_reason = out.reason;
                break;
            }
        }
        let (undo_depth, redo_depth) = self.history_depth(sprite_id);
        Ok(MultiUndoOutcome {
            labels,
            reason: last_reason,
            summary: last_summary.expect("at least one iteration"),
            undo_depth,
            redo_depth,
            reloaded_from_disk: reloaded_any,
        })
    }

    /// Exports files to `config.exports_dir` and returns their paths and metadata.
    pub fn export_sprite(
        &mut self,
        sprite_id: &str,
        opts: &ExportOptions,
    ) -> Result<(Vec<LocalExportFile>, bool), StoreError> {
        let (files, reloaded) = {
            let (entry, reloaded) = self.load_and_sync_entry(sprite_id)?;
            let session = entry.session.as_ref().expect("loaded");
            let files = session.export(opts)?;
            entry.meta.last_used_at_ms = now_ms();
            (files, reloaded)
        };
        if reloaded {
            self.persist_after_reload(sprite_id)?;
        }

        fs::create_dir_all(&self.config.exports_dir).map_err(|e| {
            StoreError::internal(format!(
                "Could not create exports directory {}: {e}",
                self.config.exports_dir.display()
            ))
        })?;

        let mut written = Vec::with_capacity(files.len());
        for file in files {
            let safe_name = sanitize_filename(&file.name);
            let out_path = self.config.exports_dir.join(&safe_name);
            let replaced = fs::read(&out_path).is_ok_and(|old| old != file.bytes);
            write_atomic(&out_path, &file.bytes)?;
            written.push(LocalExportFile {
                replaced,
                name: safe_name,
                mime: file.mime,
                size: file.bytes.len(),
                path: out_path,
            });
        }
        Ok((written, reloaded))
    }

    /// Lists all tracked sprites, most recently used first.
    pub fn list_sprites(&mut self) -> Vec<SpriteListEntry> {
        // Another server on the same folder may have created sprites since this one started.
        let _ = self.load_index();
        let mut entries: Vec<&PersistedEntry> = self.sprites.values().map(|s| &s.meta).collect();
        entries.sort_by(|a, b| {
            b.last_used_at_ms
                .cmp(&a.last_used_at_ms)
                .then_with(|| a.sprite_id.cmp(&b.sprite_id))
        });
        entries
            .into_iter()
            .map(|e| SpriteListEntry {
                sprite_id: e.sprite_id.clone(),
                name: e.name.clone(),
                path: e.aseprite_path.display().to_string(),
                width: e.width,
                height: e.height,
                frames: e.frames,
                layers: e.layers,
                created_at: format_iso_ms(e.created_at_ms),
                last_used_at: format_iso_ms(e.last_used_at_ms),
            })
            .collect()
    }

    /// Returns the cached shared `pixels_grid` legend for `sprite_id`, if any.
    pub fn sprite_legend(&self, sprite_id: &str) -> Option<&serde_json::Map<String, serde_json::Value>> {
        self.legends.get(sprite_id)
    }

    /// Merges `entries` into the cached shared `pixels_grid` legend for `sprite_id`.
    pub fn update_sprite_legend(&mut self, sprite_id: &str, entries: &serde_json::Map<String, serde_json::Value>) {
        if entries.is_empty() {
            return;
        }
        let target = self.legends.entry(sprite_id.to_owned()).or_default();
        for (k, v) in entries {
            target.insert(k.clone(), v.clone());
        }
    }

    /// Deletes a sprite from the store. Removes its `.aseprite` file only if sprite-mcp created it.
    pub fn delete_sprite(&mut self, sprite_id: &str) -> Result<Option<PathBuf>, StoreError> {
        // The sprite may be one another server on the same folder created.
        let _ = self.load_index();
        let entry = self.sprites.remove(sprite_id).ok_or_else(|| {
            StoreError::sprite_not_found(format!(
                "No sprite \"{sprite_id}\". Use list_sprites to see existing sprites."
            ))
        })?;
        self.deleted.insert(sprite_id.to_owned());
        self.legends.remove(sprite_id);
        let snap = self.snapshot_path(sprite_id);
        let _ = fs::remove_file(snap);
        let removed_file = if entry.meta.owned_file {
            if entry.meta.aseprite_path.exists() {
                let _ = fs::remove_file(&entry.meta.aseprite_path);
            }
            Some(entry.meta.aseprite_path)
        } else {
            None
        };
        self.save_index()?;
        Ok(removed_file)
    }

    // ---- Internal helpers ------------------------------------------------------------------

    fn write_snapshot(&self, sprite_id: &str, session: &Session) -> Result<(), StoreError> {
        fs::create_dir_all(self.snapshots_dir())
            .map_err(|e| StoreError::internal(format!("Could not create snapshots dir: {e}")))?;
        let bytes = session.save()?;
        write_atomic(&self.snapshot_path(sprite_id), &bytes)
    }

    fn persist_after_reload(&self, sprite_id: &str) -> Result<(), StoreError> {
        if let Some(entry) = self.sprites.get(sprite_id) {
            if let Some(ref session) = entry.session {
                self.write_snapshot(sprite_id, session)?;
            }
        }
        self.save_index()
    }

    fn allocate_aseprite_path(&self, name: &str, sprite_id: &str) -> PathBuf {
        let stem = sanitize_stem(name);
        let candidate = self.config.dir.join(format!("{stem}.aseprite"));
        let taken = candidate.exists()
            || self
                .sprites
                .values()
                .any(|s| s.meta.aseprite_path == candidate);
        if !taken {
            candidate
        } else {
            self.config
                .dir
                .join(format!("{stem}-{sprite_id}.aseprite"))
        }
    }

    /// Loads the sprite's session into memory if needed and checks its `.aseprite` file on disk
    /// for external edits. Returns `(entry, reloaded_from_disk)`.
    fn load_and_sync_entry(
        &mut self,
        sprite_id: &str,
    ) -> Result<(&mut LiveSprite, bool), StoreError> {
        let snap_path = self.snapshot_path(sprite_id);
        // Another server on the same folder may have created or deleted sprites.
        let _ = self.load_index();
        let entry = self.sprites.get_mut(sprite_id).ok_or_else(|| {
            StoreError::sprite_not_found(format!(
                "No sprite \"{sprite_id}\" (it may have been deleted). Use list_sprites to see existing sprites."
            ))
        })?;
        if entry.meta.aseprite_path.is_dir() {
            return Err(StoreError::invalid_input(format!(
                "{} is a folder, not a file, so sprite \"{sprite_id}\" cannot be read or saved. Remove or rename the folder{}.",
                entry.meta.aseprite_path.display(),
                if entry.meta.owned_file { " and the next call writes the sprite again" } else { " and put the file back" }
            )));
        }

        // The `.aseprite` file may have been deleted. A file this server made is written again
        // from the last saved state; a file the user opened in place is theirs to put back.
        let disk_fp = match file_fingerprint(&entry.meta.aseprite_path) {
            Ok(fp) => fp,
            Err(_) => {
                let recoverable = entry.meta.owned_file && (entry.session.is_some() || snap_path.exists());
                if !recoverable {
                    return Err(StoreError::sprite_not_found(format!(
                        "The .aseprite file for sprite \"{sprite_id}\" is missing at \"{}\". Put the file back, or call delete_sprite and import or create it again.",
                        entry.meta.aseprite_path.display()
                    )));
                }
                if entry.session.is_none() {
                    let bytes = fs::read(&snap_path).map_err(|e| {
                        StoreError::internal(format!("Could not read sprite snapshot: {e}"))
                    })?;
                    entry.session = Some(Session::load(&bytes)?);
                }
                let fp = write_aseprite_file(&entry.meta.aseprite_path, entry.session.as_ref().expect("loaded"))?;
                entry.meta.last_fingerprint = Some(fp);
                fp
            }
        };

        // Load in-memory session from snapshot (or fall back to decoding `.aseprite`) if cold.
        if entry.session.is_none() {
            if snap_path.exists() {
                let bytes = fs::read(&snap_path).map_err(|e| {
                    StoreError::internal(format!("Could not read sprite snapshot: {e}"))
                })?;
                entry.session = Some(Session::load(&bytes)?);
            } else {
                let bytes = fs::read(&entry.meta.aseprite_path).map_err(|e| {
                    StoreError::internal(format!(
                        "Could not read {}: {e}",
                        entry.meta.aseprite_path.display()
                    ))
                })?;
                let (doc, _) = decode_aseprite_with_warnings(&entry.meta.name, &bytes)
                    .map_err(EngineError::from)?;
                entry.session = Some(Session::from_document(doc)?);
                entry.meta.last_fingerprint = Some(disk_fp);
            }
        }

        // Detect external modification of the `.aseprite` file.
        let mut reloaded = false;
        if entry.meta.last_fingerprint != Some(disk_fp) {
            let bytes = fs::read(&entry.meta.aseprite_path).map_err(|e| {
                StoreError::internal(format!(
                    "Could not reload modified file {}: {e}",
                    entry.meta.aseprite_path.display()
                ))
            })?;
            let (doc, _) = decode_aseprite_with_warnings(&entry.meta.name, &bytes).map_err(|e| {
                let mut err = StoreError::from(EngineError::from(e));
                err.message = format!(
                    "The file {} changed on disk and can no longer be read ({}). Nothing was changed. Restore or fix the file{}.",
                    entry.meta.aseprite_path.display(),
                    err.message.trim_end_matches('.'),
                    if entry.meta.owned_file {
                        ", or delete it and the next call writes it again from the last saved state"
                    } else {
                        ", or call delete_sprite and import it again"
                    }
                );
                err
            })?;
            let session = entry.session.as_mut().expect("loaded");
            let record = session.apply_with("external edit", |cur| {
                // The palette lock is not part of an Aseprite file, so it carries over.
                let lock = cur.palette_lock;
                *cur = doc;
                cur.palette_lock = lock;
                Ok(())
            })?;
            push_history(&mut entry.history, &mut entry.cursor, "external edit".into(), record);
            let summary = session.summary();
            update_meta_after_edit(&mut entry.meta, &summary, disk_fp);
            reloaded = true;
        }

        Ok((entry, reloaded))
    }
}

fn push_history(history: &mut Vec<HistoryStep>, cursor: &mut usize, label: String, undo: UndoRecord) {
    history.truncate(*cursor);
    history.push(HistoryStep {
        label,
        undo: Some(undo),
        redo: None,
    });
    if history.len() > HISTORY_LIMIT {
        let drop_count = history.len() - HISTORY_LIMIT;
        history.drain(0..drop_count);
    }
    *cursor = history.len();
}

fn history_listing(entry: &LiveSprite) -> HistoryListing {
    HistoryListing {
        labels: entry.history.iter().map(|s| s.label.clone()).collect(),
        cursor: entry.cursor,
        can_undo: entry.cursor > 0,
        can_redo: entry.cursor < entry.history.len(),
    }
}

fn opaque_bounds(buf: &sprite_core::canvas::CanvasBuffer, ox: i32, oy: i32) -> Option<[i32; 4]> {
    let (w, h) = (buf.width() as i32, buf.height() as i32);
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    for y in 0..h {
        for x in 0..w {
            if buf.get_pixel(x, y).a != 0 {
                let (cx, cy) = (x + ox, y + oy);
                if cx < min_x { min_x = cx; }
                if cy < min_y { min_y = cy; }
                if cx > max_x { max_x = cx; }
                if cy > max_y { max_y = cy; }
            }
        }
    }
    if min_x <= max_x {
        Some([min_x, min_y, max_x, max_y])
    } else {
        None
    }
}

fn update_meta_after_edit(
    meta: &mut PersistedEntry,
    summary: &SpriteSummary,
    fp: FileFingerprint,
) {
    meta.width = summary.width;
    meta.height = summary.height;
    meta.frames = summary.frames;
    meta.layers = summary.layers.len();
    meta.last_used_at_ms = now_ms();
    meta.last_fingerprint = Some(fp);
}

/// Writes the sprite's file after an edit. When the file cannot be written the edit is taken
/// back, so a failed call leaves the sprite as it was and can be sent again.
fn write_or_revert(path: &Path, session: &mut Session, record: &UndoRecord) -> Result<FileFingerprint, StoreError> {
    write_aseprite_file(path, session).inspect_err(|_| {
        let _ = session.revert(record);
    })
}

fn write_aseprite_file(path: &Path, session: &Session) -> Result<FileFingerprint, StoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            StoreError::internal(format!("Could not create directory {}: {e}", parent.display()))
        })?;
    }
    let bytes = encode_aseprite(session.document())
        .map_err(|e| StoreError::internal(format!("Could not encode .aseprite: {e}")))?;
    write_atomic(path, &bytes)?;
    file_fingerprint(path)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let parent = path
        .parent()
        .ok_or_else(|| StoreError::internal("Cannot write to a path without a parent directory"))?;
    fs::create_dir_all(parent).map_err(|e| {
        StoreError::internal(format!("Could not create directory {}: {e}", parent.display()))
    })?;
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("sprite");
    let tmp = parent.join(format!(".{file_name}.tmp.{pid}.{seq}"));
    // Flushed to disk before the rename, so a crash cannot leave an empty file under the name.
    let written = File::create(&tmp).and_then(|mut f| {
        use std::io::Write;
        f.write_all(bytes)?;
        f.sync_all()
    });
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(StoreError::internal(format!(
            "Could not write temporary file {}: {e}",
            tmp.display()
        )));
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(StoreError::internal(format!(
            "Could not rename {} to {}: {e}",
            tmp.display(),
            path.display()
        )));
    }
    Ok(())
}

fn entry_json(entry: &PersistedEntry) -> serde_json::Value {
    serde_json::to_value(entry).unwrap_or(serde_json::Value::Null)
}

fn sans_last_used(entry: &serde_json::Value) -> serde_json::Value {
    let mut e = entry.clone();
    if let Some(obj) = e.as_object_mut() {
        obj.remove("last_used_at_ms");
    }
    e
}

fn file_fingerprint(path: &Path) -> Result<FileFingerprint, StoreError> {
    let meta = fs::metadata(path).map_err(|e| {
        StoreError::internal(format!("Could not stat {}: {e}", path.display()))
    })?;
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Ok(FileFingerprint {
        len: meta.len(),
        mtime_nanos,
    })
}

fn absolutize(path: &Path) -> Result<PathBuf, StoreError> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        let cwd = std::env::current_dir()
            .map_err(|e| StoreError::internal(format!("Could not determine working dir: {e}")))?;
        Ok(cwd.join(path))
    }
}

fn sanitize_stem(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let trimmed = cleaned.trim_matches('_');
    if trimmed.is_empty() {
        "sprite".into()
    } else {
        trimmed.into()
    }
}

fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && *c != '/' && *c != '\\')
        .take(180)
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "export.bin".into()
    } else {
        cleaned
    }
}

fn decode_inline_base64(input: &str) -> Result<Vec<u8>, StoreError> {
    let cleaned: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if cleaned.len() > (MAX_INLINE_BYTES / 3 + 1) * 4 + 1024 {
        return Err(StoreError::limit_exceeded(
            format!("Inline data_base64 may hold at most {MAX_INLINE_BYTES} bytes (256 KiB) once decoded. Use \"path\" for larger local files."),
            serde_json::json!({ "what": "request size", "max_bytes": MAX_INLINE_BYTES }),
        ));
    }
    let normalized = cleaned.replace('-', "+").replace('_', "/");
    let padded = match normalized.len() % 4 {
        0 => normalized,
        2 => format!("{normalized}=="),
        3 => format!("{normalized}="),
        _ => return Err(StoreError::invalid_input("data_base64 is not valid base64.")),
    };
    let bytes = STANDARD
        .decode(padded.as_bytes())
        .map_err(|_| StoreError::invalid_input("data_base64 is not valid base64."))?;
    if bytes.len() > MAX_INLINE_BYTES {
        return Err(StoreError::limit_exceeded(
            format!("Inline data_base64 may hold at most {MAX_INLINE_BYTES} bytes (256 KiB) once decoded. Use \"path\" for larger local files."),
            serde_json::json!({ "what": "request size", "max_bytes": MAX_INLINE_BYTES }),
        ));
    }
    Ok(bytes)
}

/// Generates `spr_` + 22 URL-safe base64 characters (16 random bytes).
fn new_sprite_id() -> String {
    let mut buf = [0u8; 16];
    let filled = File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .is_ok();
    if !filled {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed) as u128;
        let pid = std::process::id() as u128;
        let mixed = nanos ^ (seq << 64) ^ (pid << 32);
        buf = mixed.to_le_bytes();
    }
    format!("spr_{}", URL_SAFE_NO_PAD.encode(buf))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Formats a Unix millisecond timestamp as RFC 3339 UTC (`YYYY-MM-DDTHH:MM:SS.sssZ`).
fn format_iso_ms(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let millis = ms % 1000;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{millis:03}Z")
}

/// Howard Hinnant's civil-from-days algorithm (days since 1970-01-01).
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}
