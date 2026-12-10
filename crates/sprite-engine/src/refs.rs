//! References from operations to layers, frames, colors, and other document objects.

use crate::error::{EngineError, ErrorCode};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sprite_core::{
    color::Rgba,
    document::{Document, LayerId},
};

/// A layer, by numeric id or by exact name. A name must match exactly one layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum LayerRef {
    /// Layer id, as listed in the sprite summary.
    Id(u32),
    /// Exact layer name (case sensitive).
    Name(String),
}

/// A color: a hex string (`"#rgb"`, `"#rrggbb"`, `"#rrggbbaa"`) or `"transparent"`, or a
/// palette entry as `{ "index": n }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ColorRef {
    /// `"#rgb"`, `"#rrggbb"`, `"#rrggbbaa"`, or `"transparent"`.
    Hex(#[schemars(regex(pattern = r"^\s*(#([0-9a-fA-F]{3}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})|[Tt][Rr][Aa][Nn][Ss][Pp][Aa][Rr][Ee][Nn][Tt])\s*$"))] String),
    /// A palette entry. In indexed mode a palette given with an opaque first color gets a
    /// transparent entry in front of it, so its colors start at index 1 (see `transparent_index`
    /// in the sprite summary).
    Index {
        /// Palette index, starting at 0.
        index: u8,
    },
}

/// One cel: a layer and a frame. Drawing, effect, and transform operations need an image layer
/// that is visible and unlocked (its groups too); a hidden or locked layer fails with
/// `invalid_input` until `set_layer` shows or unlocks it. In an operation's main `target`,
/// `frames` repeats the operation on several frames of the layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Target {
    /// Layer id or exact name.
    pub layer: LayerRef,
    /// Frame index, starting at 0. Defaults to 0.
    #[serde(default)]
    pub frame: usize,
    /// Repeat the operation on each of these frames instead of `frame`: an index, a list,
    /// `{ "from", "to" }`, `{ "tag" }`, or `"all"`. Only in an operation's main `target`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<FrameSel>,
}

/// One cel: a layer and a frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CelRef {
    /// Layer id or exact name.
    pub layer: LayerRef,
    /// Frame index, starting at 0. Defaults to 0.
    #[serde(default)]
    pub frame: usize,
}

impl CelRef {
    /// This cel as an operation target.
    pub fn target(&self) -> Target {
        Target {
            layer: self.layer.clone(),
            frame: self.frame,
            frames: None,
        }
    }
}

impl Target {
    /// Fails when `frames` is set on a target that names exactly one cel (`what` says which).
    pub fn single(&self, what: &str) -> Result<(), EngineError> {
        if self.frames.is_some() {
            return Err(EngineError::invalid(format!(
                "{what} names one cel, so it takes `frame`, not `frames`"
            )));
        }
        Ok(())
    }
}

/// A set of frames: one index, a list of indexes, an inclusive range `{ "from", "to" }`, the
/// frames of a tag `{ "tag": "walk" }`, or `"all"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum FrameSel {
    /// One frame index.
    One(usize),
    /// Several frame indexes.
    List(Vec<usize>),
    /// Inclusive range of frame indexes.
    Range {
        /// First frame.
        from: usize,
        /// Last frame (inclusive).
        to: usize,
    },
    /// Every frame of the named tag.
    Tag {
        /// Tag name.
        tag: String,
    },
    /// The keyword `"all"`: every frame.
    All(
        #[serde(deserialize_with = "all_keyword")]
        #[schemars(schema_with = "crate::schema::all_keyword_schema")]
        String,
    ),
}

/// Accepts only the string `"all"`, so any other string fails like any other bad frame selection.
fn all_keyword<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let word = String::deserialize(deserializer)?;
    if word == "all" {
        Ok(word)
    } else {
        Err(serde::de::Error::custom(format!("unknown frame keyword '{word}'")))
    }
}

/// Longest layer, tag, slice, or sprite name, and longest user data text, in characters.
pub const MAX_NAME_CHARS: usize = 256;

/// Fails with `invalid_input` when `text` is longer than `MAX_NAME_CHARS` characters.
pub fn check_name(what: &str, text: &str) -> Result<(), EngineError> {
    let n = text.chars().count();
    if n > MAX_NAME_CHARS {
        return Err(EngineError::invalid(format!(
            "{what} is {n} characters; the most is {MAX_NAME_CHARS}"
        )));
    }
    Ok(())
}

/// The `{ id, name }` listing of every layer, attached to failed layer references.
fn layer_listing(doc: &Document) -> serde_json::Value {
    let layers: Vec<serde_json::Value> = doc
        .layers()
        .iter()
        .map(|l| serde_json::json!({ "id": l.id, "name": l.name }))
        .collect();
    serde_json::json!({ "layers": layers })
}

/// Resolves a layer reference. On failure the error lists every layer in `details.layers`.
pub fn resolve_layer(doc: &Document, r: &LayerRef) -> Result<LayerId, EngineError> {
    match r {
        LayerRef::Id(id) => match doc.layer(*id) {
            Some(l) => Ok(l.id),
            None => Err(EngineError::new(ErrorCode::LayerNotFound, format!("No layer has id {id}"))
                .with_details(layer_listing(doc))),
        },
        LayerRef::Name(name) => {
            let matches: Vec<LayerId> = doc.layers().iter().filter(|l| &l.name == name).map(|l| l.id).collect();
            match matches.as_slice() {
                [id] => Ok(*id),
                [] => Err(EngineError::new(ErrorCode::LayerNotFound, format!("No layer is named '{name}'"))
                    .with_details(layer_listing(doc))),
                many => Err(EngineError::new(
                    ErrorCode::LayerAmbiguous,
                    format!("{} layers are named '{name}'; reference one by id", many.len()),
                )
                .with_details(layer_listing(doc))),
            }
        }
    }
}

/// Parses a hex color or `"transparent"` without going through any slicing that could split a
/// multi-byte character.
pub fn parse_hex_color(text: &str) -> Result<Rgba, EngineError> {
    let bad = || {
        EngineError::invalid(format!(
            "Invalid color '{text}': use \"#rgb\", \"#rrggbb\", \"#rrggbbaa\", \"transparent\", or {{ \"index\": n }}"
        ))
    };
    // A color quoted twice ("\"#ff0000\"") is taken as meant.
    let trimmed = text.trim().trim_matches('"').trim();
    if trimmed.eq_ignore_ascii_case("transparent") {
        return Ok(Rgba::TRANSPARENT);
    }
    let digits = trimmed.strip_prefix('#').ok_or_else(bad)?;
    let nibbles: Vec<u8> = digits
        .chars()
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<Vec<u8>>>()
        .ok_or_else(bad)?;
    let byte = |i: usize| nibbles[i] * 16 + nibbles[i + 1];
    match nibbles.len() {
        3 => Ok(Rgba::new(nibbles[0] * 17, nibbles[1] * 17, nibbles[2] * 17, 255)),
        6 => Ok(Rgba::new(byte(0), byte(2), byte(4), 255)),
        8 => Ok(Rgba::new(byte(0), byte(2), byte(4), byte(6))),
        _ => Err(bad()),
    }
}

/// Resolves a color to RGBA. Palette indexes read the document palette; hex colors are returned as
/// given (drawing code maps them to the color mode).
pub fn resolve_color(doc: &Document, c: &ColorRef) -> Result<Rgba, EngineError> {
    match c {
        ColorRef::Hex(text) => parse_hex_color(text),
        ColorRef::Index { index } => doc.palette.get(*index as usize).ok_or_else(|| {
            EngineError::invalid(format!(
                "Palette index {index} is out of range (palette has {} colors)",
                doc.palette.len()
            ))
        }),
    }
}

fn check_frame(doc: &Document, frame: usize) -> Result<usize, EngineError> {
    let total = doc.frame_count();
    if frame >= total {
        return Err(EngineError::new(
            ErrorCode::FrameOutOfRange,
            format!("Frame {frame} is out of range (sprite has {total} frames, 0..={})", total - 1),
        )
        .with_details(serde_json::json!({ "frame": frame, "frames": total })));
    }
    Ok(frame)
}

/// Checks that a single frame index exists.
pub fn resolve_frame(doc: &Document, frame: usize) -> Result<usize, EngineError> {
    check_frame(doc, frame)
}

/// Resolves a frame selection to sorted, de-duplicated, in-range frame indexes (never empty).
pub fn resolve_frames(doc: &Document, sel: &FrameSel) -> Result<Vec<usize>, EngineError> {
    let mut frames = match sel {
        FrameSel::One(f) => vec![check_frame(doc, *f)?],
        FrameSel::List(list) => list.iter().map(|f| check_frame(doc, *f)).collect::<Result<Vec<_>, _>>()?,
        FrameSel::Range { from, to } => {
            if from > to {
                return Err(EngineError::invalid(format!("Frame range {from}..={to} is reversed")));
            }
            check_frame(doc, *to)?;
            (*from..=*to).collect()
        }
        FrameSel::Tag { tag } => {
            let t = find_tag(doc, tag)?;
            check_frame(doc, t.to)?;
            (t.from..=t.to).collect()
        }
        FrameSel::All(word) if word == "all" => (0..doc.frame_count()).collect(),
        FrameSel::All(word) => {
            return Err(EngineError::invalid(format!(
                "Unknown frame selection '{word}': use an index, a list, {{ \"from\", \"to\" }}, {{ \"tag\" }}, or \"all\""
            )))
        }
    };
    frames.sort_unstable();
    frames.dedup();
    if frames.is_empty() {
        return Err(EngineError::invalid("Frame selection is empty"));
    }
    Ok(frames)
}

/// Finds the one tag with this name.
pub fn find_tag<'a>(doc: &'a Document, name: &str) -> Result<&'a sprite_core::document::FrameTag, EngineError> {
    let matches: Vec<_> = doc.tags().iter().filter(|t| t.name == name).collect();
    match matches.as_slice() {
        [tag] => Ok(tag),
        [] => {
            let names: Vec<&str> = doc.tags().iter().map(|t| t.name.as_str()).collect();
            Err(EngineError::new(ErrorCode::TagNotFound, format!("No tag is named '{name}'"))
                .with_details(serde_json::json!({ "tags": names })))
        }
        many => Err(EngineError::invalid(format!("{} tags are named '{name}'", many.len()))),
    }
}
