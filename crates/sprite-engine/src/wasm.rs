//! WebAssembly bindings used by the Worker. Compiled only for `wasm32`.
//!
//! Every JSON input goes through [`crate::schema::parse_ops`] or [`crate::schema::parse_input`],
//! so a bad field comes back as an `invalid_input` error naming the field path. Every failure is
//! thrown to JavaScript as a string holding the serialized [`EngineError`]
//! (`{ code, message, op_index?, details? }`).
//!
//! Panics: `wasm32-unknown-unknown` aborts on panic (there is no unwinding, so
//! `std::panic::catch_unwind` cannot catch anything), and an abort is a WebAssembly trap. The
//! engine is written so agent input cannot reach a panic, and the Worker test suite feeds every
//! entry point malformed input to confirm each one returns an error instead of trapping. If a
//! trap ever happens anyway, the Worker maps it to an `internal` error and must drop the
//! instance, because a trap can leave Rust state half updated.

use crate::error::EngineError;
use crate::export::{ExportFile, ExportJob, ExportOptions, FileBody, SVG_PIECE_BYTES};
use sprite_core::codecs::svg_codec::SvgPieces;
use crate::read::ReadRequest;
use crate::record::UndoRecord;
use crate::render::PreviewOptions;
use crate::schema::{parse_input, parse_ops};
use crate::session::{ApplyResult, CreateSpec, ImportSpec, PasteSpec, PaletteFileFormat, Session};
use js_sys::{Array, Object, Reflect, Uint8Array};
use serde::Serialize;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(typescript_custom_section)]
const TS_TYPES: &'static str = r#"
/** Result of `apply` and `apply_palette_file`. */
export interface WasmApplyResult {
  /** Serialized `ApplyResult`: `{ applied, summary, created }`. */
  result_json: string;
  /** Serialized `UndoRecord`; pass it to `revert` to undo this edit. */
  undo_record: Uint8Array;
}

/** Result of `revert`. */
export interface WasmRevertResult {
  /** Serialized `SpriteSummary` after the revert. */
  summary_json: string;
  /** Serialized `UndoRecord` that reapplies the reverted edit (redo). */
  inverse_record: Uint8Array;
}

/** Result of `WasmSession.import`. */
export interface WasmImport {
  /** The imported sprite. */
  session: WasmSession;
  /** JSON array of strings describing data that could not be kept. */
  warnings_json: string;
}

/** Result of `render`. */
export interface WasmRenderResult {
  /** The PNG file bytes. */
  png: Uint8Array;
  /** Serialized `RenderedImage` metadata: `{ width, height, scale, frames }`. */
  meta_json: string;
}

/** One file produced by `export`. */
export interface WasmExportFile {
  name: string;
  mime: string;
  bytes: Uint8Array;
}

/** One file from `WasmExport.next`. Without `bytes`, read it with `WasmExport.piece`. */
export interface WasmStreamedFile {
  name: string;
  mime: string;
  /** Size of the whole file in bytes. */
  size: number;
  bytes?: Uint8Array;
}
"#;

/// Converts an engine error into the string thrown to JavaScript.
fn throw(err: EngineError) -> JsValue {
    JsValue::from_str(&json(&err))
}

/// Serializes engine output. Engine types serialize infallibly (plain structs, string keys), so
/// a failure here is an engine bug, reported as a serialized `internal` error rather than a panic.
fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|e| {
        format!(
            r#"{{"code":"internal","message":"could not serialize engine output: {}"}}"#,
            e.to_string().replace(['"', '\\'], "'")
        )
    })
}

fn to_json<T: Serialize>(value: &T) -> Result<String, JsValue> {
    serde_json::to_string(value)
        .map_err(|e| throw(EngineError::internal(format!("could not serialize engine output: {e}"))))
}

/// Builds a plain JavaScript object from string keys and values.
fn object(fields: &[(&str, JsValue)]) -> Result<JsValue, JsValue> {
    let obj = Object::new();
    for (key, value) in fields {
        Reflect::set(&obj, &JsValue::from_str(key), value)
            .map_err(|_| throw(EngineError::internal(format!("could not set {key} on a result object"))))?;
    }
    Ok(obj.into())
}

fn apply_output(result: &ApplyResult, record: &UndoRecord) -> Result<JsValue, JsValue> {
    object(&[
        ("result_json", JsValue::from_str(&to_json(result)?)),
        ("undo_record", Uint8Array::from(record.to_bytes().as_slice()).into()),
    ])
}

fn export_file(file: ExportFile) -> Result<JsValue, JsValue> {
    object(&[
        ("name", JsValue::from_str(&file.name)),
        ("mime", JsValue::from_str(&file.mime)),
        ("bytes", Uint8Array::from(file.bytes.as_slice()).into()),
    ])
}

/// An export in progress (from `WasmSession.export_job`). It holds its own view of the sprite,
/// so it stays valid when the session is edited or freed.
#[wasm_bindgen]
pub struct WasmExport {
    job: ExportJob,
    /// The SVG the last `next` returned without bytes, read with `piece`.
    pieces: Option<SvgPieces>,
}

#[wasm_bindgen]
impl WasmExport {
    /// The next file as `{ name, mime, size, bytes? }`, or `undefined` when the export is
    /// complete. Without `bytes` (a large SVG), read the file with `piece` until it returns
    /// `undefined`; the pieces add up to `size` bytes. Fails with `limit_exceeded` once the files
    /// so far pass the export budget.
    #[wasm_bindgen(unchecked_return_type = "WasmStreamedFile | undefined")]
    pub fn next(&mut self) -> Result<JsValue, JsValue> {
        self.pieces = None;
        let Some(file) = self.job.next_streamed().map_err(throw)? else {
            return Ok(JsValue::UNDEFINED);
        };
        let mut fields = vec![
            ("name", JsValue::from_str(&file.name)),
            ("mime", JsValue::from_str(&file.mime)),
            ("size", JsValue::from_f64(file.size as f64)),
        ];
        match file.body {
            FileBody::Bytes(bytes) => fields.push(("bytes", Uint8Array::from(bytes.as_slice()).into())),
            FileBody::Svg(pieces) => self.pieces = Some(pieces),
        }
        object(&fields)
    }

    /// The next piece (about 1 MiB) of the file the last `next` returned without bytes, or
    /// `undefined` once it is complete.
    #[wasm_bindgen(unchecked_return_type = "Uint8Array | undefined")]
    pub fn piece(&mut self) -> JsValue {
        match self.pieces.as_mut().and_then(|p| p.next_piece(SVG_PIECE_BYTES)) {
            Some(piece) => Uint8Array::from(piece.as_bytes()).into(),
            None => {
                self.pieces = None;
                JsValue::UNDEFINED
            }
        }
    }
}

/// Size of the engine's WebAssembly linear memory, in bytes. Linear memory only grows, so this is
/// the high-water mark of everything the engine has held at once since it was instantiated.
#[wasm_bindgen]
pub fn memory_bytes() -> f64 {
    (core::arch::wasm32::memory_size(0) * 65536) as f64
}

/// One sprite being edited. The session keeps no undo history: `apply` returns an undo record
/// for the host to store and `revert` takes one back.
#[wasm_bindgen]
pub struct WasmSession {
    inner: Session,
}

#[wasm_bindgen]
impl WasmSession {
    /// Creates a sprite from a `CreateSpec` JSON object.
    pub fn create(spec_json: &str) -> Result<WasmSession, JsValue> {
        let spec: CreateSpec = parse_input(spec_json).map_err(throw)?;
        Ok(WasmSession {
            inner: Session::create(&spec).map_err(throw)?,
        })
    }

    /// Loads a project saved with `save`.
    pub fn load(bytes: &[u8]) -> Result<WasmSession, JsValue> {
        Ok(WasmSession {
            inner: Session::load(bytes).map_err(throw)?,
        })
    }

    /// Imports an `.aseprite`, PNG, GIF, or sprite sheet file described by an `ImportSpec` JSON
    /// object. Returns `{ session, warnings_json }`.
    #[wasm_bindgen(unchecked_return_type = "WasmImport")]
    pub fn import(bytes: &[u8], spec_json: &str) -> Result<JsValue, JsValue> {
        let spec: ImportSpec = parse_input(spec_json).map_err(throw)?;
        let (inner, warnings) = Session::import(bytes, &spec).map_err(throw)?;
        object(&[
            ("session", WasmSession { inner }.into()),
            ("warnings_json", JsValue::from_str(&to_json(&warnings)?)),
        ])
    }

    /// Applies a JSON array of operations atomically. Returns `{ result_json, undo_record }`.
    /// On failure the sprite is unchanged and the error's `op_index` names the failing operation.
    #[wasm_bindgen(unchecked_return_type = "WasmApplyResult")]
    pub fn apply(&mut self, ops_json: &str, label: Option<String>) -> Result<JsValue, JsValue> {
        let ops = parse_ops(ops_json).map_err(throw)?;
        let (result, record) = self.inner.apply(&ops, label.as_deref()).map_err(throw)?;
        apply_output(&result, &record)
    }

    /// Pastes another sprite into this one as a new top layer, as one undo step. The source is a
    /// project saved with `save` when `spec_json` is `undefined`, or else a file to import with
    /// that `ImportSpec`. `paste_json` is a `PasteSpec`. Returns
    /// `{ result_json, undo_record, warnings_json }`.
    #[wasm_bindgen(unchecked_return_type = "WasmApplyResult & { warnings_json: string }")]
    pub fn paste(&mut self, bytes: &[u8], spec_json: Option<String>, paste_json: &str) -> Result<JsValue, JsValue> {
        let paste: PasteSpec = parse_input(paste_json).map_err(throw)?;
        let (source, warnings) = match spec_json {
            Some(spec_json) => {
                let spec: ImportSpec = parse_input(&spec_json).map_err(throw)?;
                Session::import(bytes, &spec).map_err(throw)?
            }
            None => (Session::load(bytes).map_err(throw)?, Vec::new()),
        };
        let (result, record) = self.inner.paste(source.document(), &paste).map_err(throw)?;
        object(&[
            ("result_json", JsValue::from_str(&to_json(&result)?)),
            ("undo_record", Uint8Array::from(record.to_bytes().as_slice()).into()),
            ("warnings_json", JsValue::from_str(&to_json(&warnings)?)),
        ])
    }

    /// Replaces the palette with a palette file (`format` is `"gpl"`, `"pal"`, or `"hex"`) as
    /// one undo step. Returns `{ result_json, undo_record }`.
    #[wasm_bindgen(unchecked_return_type = "WasmApplyResult")]
    pub fn apply_palette_file(&mut self, bytes: &[u8], format: &str) -> Result<JsValue, JsValue> {
        let format: PaletteFileFormat = parse_input(&to_json(&format)?).map_err(throw)?;
        let (result, record) = self.inner.apply_palette_file(bytes, format).map_err(throw)?;
        apply_output(&result, &record)
    }

    /// Undoes the edit an undo record describes. Returns `{ summary_json, inverse_record }`,
    /// where `inverse_record` redoes the edit. A record that does not match the current sprite
    /// fails with `invalid_input` and changes nothing.
    #[wasm_bindgen(unchecked_return_type = "WasmRevertResult")]
    pub fn revert(&mut self, record_bytes: &[u8]) -> Result<JsValue, JsValue> {
        let record = UndoRecord::from_bytes(record_bytes).map_err(throw)?;
        let inverse = self.inner.revert(&record).map_err(throw)?;
        object(&[
            ("summary_json", JsValue::from_str(&to_json(&self.inner.summary())?)),
            ("inverse_record", Uint8Array::from(inverse.to_bytes().as_slice()).into()),
        ])
    }

    /// Renders a PNG preview from a `PreviewOptions` JSON object. Returns `{ png, meta_json }`,
    /// where `meta_json` holds the image size, scale, and the frames shown in order.
    #[wasm_bindgen(unchecked_return_type = "WasmRenderResult")]
    pub fn render(&self, opts_json: &str) -> Result<JsValue, JsValue> {
        let opts: PreviewOptions = parse_input(opts_json).map_err(throw)?;
        let image = self.inner.render(&opts).map_err(throw)?;
        object(&[
            ("png", Uint8Array::from(image.png.as_slice()).into()),
            ("meta_json", JsValue::from_str(&to_json(&image)?)),
        ])
    }

    /// Reads structure, palette, or pixels from a `ReadRequest` JSON object. Returns a
    /// serialized `ReadResult`.
    pub fn read(&self, req_json: &str) -> Result<String, JsValue> {
        let req: ReadRequest = parse_input(req_json).map_err(throw)?;
        to_json(&self.inner.read(&req).map_err(throw)?)
    }

    /// Exports files described by an `ExportOptions` JSON object. Returns an array of
    /// `{ name, mime, bytes }`.
    #[wasm_bindgen(unchecked_return_type = "WasmExportFile[]")]
    pub fn export(&self, opts_json: &str) -> Result<Array, JsValue> {
        let opts: ExportOptions = parse_input(opts_json).map_err(throw)?;
        let files = self.inner.export(&opts).map_err(throw)?;
        let out = Array::new();
        // Consumed one by one, so each file leaves engine memory once copied out.
        for file in files {
            out.push(&export_file(file)?);
        }
        Ok(out)
    }

    /// Starts an export described by an `ExportOptions` JSON object whose files are made one at a
    /// time by `WasmExport.next`, so the host can store each file before the next one is made.
    pub fn export_job(&self, opts_json: &str) -> Result<WasmExport, JsValue> {
        let opts: ExportOptions = parse_input(opts_json).map_err(throw)?;
        Ok(WasmExport {
            job: self.inner.export_job(&opts).map_err(throw)?,
            pieces: None,
        })
    }

    /// Saves the sprite as a project that `load` reads back.
    pub fn save(&self) -> Result<Vec<u8>, JsValue> {
        self.inner.save().map_err(throw)
    }

    /// Saves the sprite like `save`, as an array of pieces of at most 1 MiB that join to the same
    /// bytes. Each piece is freed from engine memory once copied out.
    #[wasm_bindgen(unchecked_return_type = "Uint8Array[]")]
    pub fn save_chunks(&self) -> Result<Array, JsValue> {
        let out = Array::new();
        for chunk in self.inner.save_chunks().map_err(throw)? {
            out.push(&Uint8Array::from(chunk.as_slice()).into());
        }
        Ok(out)
    }

    /// Serialized `SpriteSummary`.
    pub fn summary(&self) -> String {
        json(&self.inner.summary())
    }
}
