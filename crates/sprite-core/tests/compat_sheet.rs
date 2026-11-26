//! Exports sprite sheets with sprite-core and with `aseprite -b --sheet --data`, then checks that
//! the PNG pixels match and that the JSON is equal after parsing (ignoring `meta.app` and
//! `meta.version`). The `packed` layout only has to be valid. Skips when Aseprite is not
//! installed.

mod compat;

use compat::{aseprite_bin, canvas_diff, corpus, fixtures, unique_temp_dir};
use serde_json::Value;
use sprite_core::{
    codecs::{
        aseprite::{decode_aseprite, encode_aseprite},
        png_atlas::{decode_png_canvas, export_spritesheet, AtlasJsonFormat, AtlasLayout, SpritesheetExportOptions},
    },
    color::Rgba,
    document::{ColorMode, Document, PlaybackDirection, Slice, SliceKey},
    userdata::{PropertyMap, PropertyValue, UserData},
};
use std::{
    collections::BTreeSet,
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    process::Command,
};

const IMAGE_NAME: &str = "sheet.png";

static ASEPRITE_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Debug, Clone)]
struct Case {
    layout: AtlasLayout,
    json: AtlasJsonFormat,
    trim: bool,
    border: u32,
    shape: u32,
    inner: u32,
    extrude: bool,
    split_tags: bool,
    split_layers: bool,
    scale: u32,
    /// `--tag <name>`.
    tag: Option<String>,
    /// `--frame-range from,to`.
    frame_range: Option<(usize, usize)>,
    /// `--layer <name>` for each.
    layers: Vec<String>,
    /// `--filename-format`.
    filename_format: Option<String>,
}

impl Case {
    fn new(layout: AtlasLayout) -> Case {
        Case {
            layout,
            json: AtlasJsonFormat::Hash,
            trim: false,
            border: 0,
            shape: 0,
            inner: 0,
            extrude: false,
            split_tags: false,
            split_layers: false,
            scale: 1,
            tag: None,
            frame_range: None,
            layers: Vec::new(),
            filename_format: None,
        }
    }

    fn options(&self, doc: &Document) -> SpritesheetExportOptions {
        let layer_id = |name: &String| doc.layers().iter().find(|l| &l.name == name).expect("layer").id;
        SpritesheetExportOptions {
            tag_id: self.tag.as_ref().map(|n| doc.tags().iter().find(|t| &t.name == n).expect("tag").id),
            frames: self.frame_range.map(|(a, b)| (a..=b).collect()),
            layers: if self.layers.is_empty() { None } else { Some(self.layers.iter().map(layer_id).collect()) },
            filename_format: self.filename_format.clone(),
            layout: self.layout,
            json_format: self.json,
            trim: self.trim,
            border_padding: self.border,
            shape_padding: self.shape,
            inner_padding: self.inner,
            extrude: self.extrude,
            scale: self.scale,
            split_layers: self.split_layers,
            split_tags: self.split_tags,
            image_name: IMAGE_NAME.into(),
        }
    }

    /// Aseprite arguments: per-document options go before the file, sheet options after it.
    fn aseprite_args(&self) -> (Vec<String>, Vec<String>) {
        let mut pre = Vec::new();
        if self.split_tags {
            pre.push("--split-tags".into());
        }
        if self.split_layers {
            pre.push("--split-layers".into());
        }
        if let Some(tag) = &self.tag {
            pre.extend(["--tag".into(), tag.clone()]);
        }
        if let Some((a, b)) = self.frame_range {
            pre.extend(["--frame-range".into(), format!("{a},{b}")]);
        }
        for layer in &self.layers {
            pre.extend(["--layer".into(), layer.clone()]);
        }
        if let Some(f) = &self.filename_format {
            pre.extend(["--filename-format".into(), f.clone()]);
        }
        let mut post: Vec<String> = Vec::new();
        let (kind, extra) = match self.layout {
            AtlasLayout::HorizontalStrip => ("horizontal", None),
            AtlasLayout::VerticalStrip => ("vertical", None),
            AtlasLayout::Rows { columns } => ("rows", Some(("--sheet-columns", columns))),
            AtlasLayout::Columns { rows } => ("columns", Some(("--sheet-rows", rows))),
            AtlasLayout::Packed => ("packed", None),
        };
        post.extend(["--sheet-type".into(), kind.into()]);
        if let Some((flag, n)) = extra {
            post.extend([flag.into(), n.to_string()]);
        }
        if self.trim {
            post.push("--trim".into());
        }
        for (flag, n) in [
            ("--border-padding", self.border),
            ("--shape-padding", self.shape),
            ("--inner-padding", self.inner),
        ] {
            if n > 0 {
                post.extend([flag.into(), n.to_string()]);
            }
        }
        if self.extrude {
            post.push("--extrude".into());
        }
        // `--scale` only applies when it follows the file.
        if self.scale != 1 {
            post.extend(["--scale".into(), self.scale.to_string()]);
        }
        let format = match self.json {
            AtlasJsonFormat::Hash => "json-hash",
            AtlasJsonFormat::Array => "json-array",
        };
        post.extend(["--format".into(), format.into()]);
        post.extend(["--list-tags".into(), "--list-layers".into(), "--list-slices".into()]);
        (pre, post)
    }
}

/// The full option matrix for one layout.
fn matrix(layout: AtlasLayout) -> Vec<Case> {
    let base = Case::new(layout);
    vec![
        base.clone(),
        Case { json: AtlasJsonFormat::Array, ..base.clone() },
        Case { trim: true, ..base.clone() },
        Case { border: 1, shape: 1, ..base.clone() },
        Case { extrude: true, ..base.clone() },
        Case { split_tags: true, ..base.clone() },
        Case { split_tags: true, trim: true, json: AtlasJsonFormat::Array, ..base.clone() },
        Case {
            trim: true,
            border: 1,
            shape: 1,
            inner: 1,
            extrude: true,
            split_tags: true,
            json: AtlasJsonFormat::Array,
            ..base.clone()
        },
        Case { split_layers: true, trim: true, ..base.clone() },
        Case { split_layers: true, split_tags: true, ..base.clone() },
        Case { scale: 2, trim: true, border: 1, ..base },
    ]
}

fn layouts() -> [AtlasLayout; 4] {
    [
        AtlasLayout::HorizontalStrip,
        AtlasLayout::VerticalStrip,
        AtlasLayout::Rows { columns: 2 },
        AtlasLayout::Columns { rows: 2 },
    ]
}

/// Runs Aseprite's sheet export on `file` and returns the decoded sheet and the parsed JSON.
fn aseprite_sheet(file: &Path, case: &Case) -> Result<(sprite_core::canvas::CanvasBuffer, Value), String> {
    let bin = aseprite_bin().expect("aseprite_sheet called without aseprite");
    let dir = unique_temp_dir();
    let png = dir.join(IMAGE_NAME);
    let json = dir.join("sheet.json");
    let (pre, post) = case.aseprite_args();
    // Concurrent Aseprite instances can hang each other in batch mode, so tests take turns.
    let _turn = ASEPRITE_TURN.lock().unwrap_or_else(|e| e.into_inner());
    let output = Command::new(&bin)
        .arg("-b")
        .args(&pre)
        .arg(file)
        .arg("--sheet")
        .arg(&png)
        .arg("--data")
        .arg(&json)
        .args(&post)
        .output()
        .map_err(|e| format!("failed to run {}: {e}", bin.display()))?;
    if !output.status.success() {
        return Err(format!("aseprite failed: {}", String::from_utf8_lossy(&output.stderr)));
    }
    let png_bytes = std::fs::read(&png).map_err(|e| format!("read aseprite png: {e}"))?;
    let json_text = std::fs::read_to_string(&json).map_err(|e| format!("read aseprite json: {e}"))?;
    let _ = std::fs::remove_dir_all(&dir);
    let canvas = decode_png_canvas(&png_bytes).map_err(|e| format!("decode aseprite png: {e:?}"))?;
    let value = serde_json::from_str(&json_text).map_err(|e| format!("parse aseprite json: {e}\n{json_text}"))?;
    Ok((canvas, value))
}

fn strip_app_version(mut v: Value) -> Value {
    if let Some(meta) = v.get_mut("meta").and_then(Value::as_object_mut) {
        meta.remove("app");
        meta.remove("version");
    }
    v
}

/// The first difference between two JSON values, as `path: ours vs theirs`.
fn json_diff(path: &str, ours: &Value, theirs: &Value) -> Option<String> {
    match (ours, theirs) {
        (Value::Object(a), Value::Object(b)) => {
            let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            for k in keys {
                let p = format!("{path}.{k}");
                match (a.get(k), b.get(k)) {
                    (Some(x), Some(y)) => {
                        if let Some(d) = json_diff(&p, x, y) {
                            return Some(d);
                        }
                    }
                    (x, y) => return Some(format!("{p}: ours {x:?} vs theirs {y:?}")),
                }
            }
            None
        }
        (Value::Array(a), Value::Array(b)) => {
            if a.len() != b.len() {
                return Some(format!("{path}: ours has {} items, theirs {}\n  ours {ours}\n  theirs {theirs}", a.len(), b.len()));
            }
            a.iter()
                .zip(b)
                .enumerate()
                .find_map(|(i, (x, y))| json_diff(&format!("{path}[{i}]"), x, y))
        }
        _ if ours == theirs => None,
        _ => Some(format!("{path}: ours {ours} vs theirs {theirs}")),
    }
}

/// Runs one case and returns a description of every mismatch, or `None`.
fn check_case(doc: &Document, file: &Path, case: &Case) -> Option<String> {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let (theirs_png, theirs_json) = match aseprite_sheet(file, case) {
            Ok(r) => r,
            Err(e) => return Some(e),
        };
        let ours = match export_spritesheet(doc, &case.options(doc)) {
            Ok(a) => a,
            Err(e) => return Some(format!("export error: {e:?}")),
        };
        let ours_png = match decode_png_canvas(&ours.png_bytes) {
            Ok(c) => c,
            Err(e) => return Some(format!("decode our png: {e:?}")),
        };
        let ours_json: Value = match serde_json::from_str(&ours.metadata_json) {
            Ok(v) => v,
            Err(e) => return Some(format!("our json does not parse: {e}\n{}", ours.metadata_json)),
        };
        let mut problems = Vec::new();
        if case.layout == AtlasLayout::Packed {
            problems.extend(check_packed(&ours_png, &ours_json, &theirs_json));
        } else {
            if let Some(d) = canvas_diff(&ours_png, &theirs_png) {
                problems.push(format!("png: {d}"));
            }
            if let Some(d) = json_diff("", &strip_app_version(ours_json), &strip_app_version(theirs_json)) {
                problems.push(format!("json {d}"));
            }
        }
        if problems.is_empty() {
            None
        } else {
            Some(problems.join("\n      "))
        }
    }));
    match result {
        Ok(r) => r,
        Err(panic) => Some(format!(
            "panicked: {}",
            panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default()
        )),
    }
}

/// Frame entries as `(name, entry)`, for either JSON format.
fn frame_entries(v: &Value) -> Vec<(String, Value)> {
    match &v["frames"] {
        Value::Object(map) => map.iter().map(|(k, e)| (k.clone(), e.clone())).collect(),
        Value::Array(list) => list
            .iter()
            .map(|e| (e["filename"].as_str().unwrap_or_default().to_owned(), e.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

fn key_shape(v: &Value) -> Value {
    match v {
        Value::Object(map) => Value::Object(map.iter().map(|(k, x)| (k.clone(), key_shape(x))).collect()),
        Value::Array(list) => Value::Array(list.iter().take(1).map(key_shape).collect()),
        _ => Value::Null,
    }
}

/// A packed sheet is valid when frames do not overlap, lie inside the sheet, every frame Aseprite
/// lists appears exactly once, and the JSON has Aseprite's key structure.
fn check_packed(png: &sprite_core::canvas::CanvasBuffer, ours: &Value, theirs: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let ours_frames = frame_entries(ours);
    let theirs_frames = frame_entries(theirs);
    let ours_names: Vec<&String> = ours_frames.iter().map(|(n, _)| n).collect();
    let theirs_names: Vec<&String> = theirs_frames.iter().map(|(n, _)| n).collect();
    let mut sorted_ours = ours_names.clone();
    sorted_ours.sort();
    let mut sorted_theirs = theirs_names.clone();
    sorted_theirs.sort();
    if sorted_ours != sorted_theirs {
        problems.push(format!("frame names differ: ours {ours_names:?} theirs {theirs_names:?}"));
    }
    let size = &ours["meta"]["size"];
    if size["w"].as_u64() != Some(png.width() as u64) || size["h"].as_u64() != Some(png.height() as u64) {
        problems.push(format!("meta.size {size} does not match the png {}x{}", png.width(), png.height()));
    }
    let rects: Vec<(i64, i64, i64, i64)> = ours_frames
        .iter()
        .map(|(_, e)| {
            let f = &e["frame"];
            (
                f["x"].as_i64().unwrap_or(-1),
                f["y"].as_i64().unwrap_or(-1),
                f["w"].as_i64().unwrap_or(-1),
                f["h"].as_i64().unwrap_or(-1),
            )
        })
        .collect();
    for (i, &(x, y, w, h)) in rects.iter().enumerate() {
        if x < 0 || y < 0 || w < 1 || h < 1 || x + w > png.width() as i64 || y + h > png.height() as i64 {
            problems.push(format!("frame {i} rect {:?} is outside the sheet", rects[i]));
        }
        for (j, &(x2, y2, w2, h2)) in rects.iter().enumerate().skip(i + 1) {
            if x < x2 + w2 && x2 < x + w && y < y2 + h2 && y2 < y + h {
                problems.push(format!("frames {i} and {j} overlap"));
            }
        }
    }
    let ours_shape = key_shape(&strip_app_version(ours.clone()));
    let theirs_shape = key_shape(&strip_app_version(theirs.clone()));
    if let Some(d) = json_diff("", &ours_shape, &theirs_shape) {
        problems.push(format!("key structure {d}"));
    }
    problems
}

fn decode(path: &Path) -> Document {
    let bytes = std::fs::read(path).expect("read fixture");
    let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("compat");
    decode_aseprite(name, &bytes).unwrap_or_else(|e| panic!("decode {}: {e:?}", path.display()))
}

fn run_cases(files: &[(PathBuf, Document)], cases_for: impl Fn(&Document) -> Vec<Case>) -> (usize, Vec<String>) {
    let mut checked = 0;
    let mut mismatches = Vec::new();
    for (path, doc) in files {
        for case in cases_for(doc) {
            checked += 1;
            if let Some(problem) = check_case(doc, path, &case) {
                mismatches.push(format!("MISMATCH {} {case:?}:\n      {problem}", path.display()));
            }
        }
    }
    (checked, mismatches)
}

#[test]
fn fixture_sheets_match_aseprite() {
    skip_without_aseprite!();
    let files: Vec<(PathBuf, Document)> = fixtures().into_iter().map(|p| (p.clone(), decode(&p))).collect();
    assert!(!files.is_empty(), "no compat fixtures found");
    let (checked, mismatches) = run_cases(&files, |doc| {
        if doc.frame_count() >= 2 {
            layouts().into_iter().flat_map(matrix).collect()
        } else {
            // Single-frame fixtures still cover layer, tag, slice, and user data metadata.
            vec![
                Case::new(AtlasLayout::HorizontalStrip),
                Case { trim: true, split_layers: true, ..Case::new(AtlasLayout::Rows { columns: 2 }) },
            ]
        }
    });
    println!("compat_sheet fixtures: {checked} cases checked");
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn packed_sheets_are_valid() {
    skip_without_aseprite!();
    let files: Vec<(PathBuf, Document)> = fixtures()
        .into_iter()
        .map(|p| (p.clone(), decode(&p)))
        .filter(|(_, d)| d.frame_count() >= 2)
        .collect();
    let (checked, mismatches) = run_cases(&files, |_| {
        let base = Case::new(AtlasLayout::Packed);
        vec![
            base.clone(),
            Case { trim: true, border: 1, shape: 1, json: AtlasJsonFormat::Array, ..base.clone() },
            Case { extrude: true, inner: 1, split_tags: true, ..base },
        ]
    });
    println!("compat_sheet packed: {checked} cases checked");
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn corpus_sheets_match_aseprite() {
    skip_without_aseprite!();
    let files: Vec<(PathBuf, Document)> = corpus().into_iter().map(|p| (p.clone(), decode(&p))).collect();
    if files.is_empty() {
        println!("SKIP: no corpus files");
        return;
    }
    let (checked, mismatches) = run_cases(&files, |_| {
        vec![
            Case::new(AtlasLayout::HorizontalStrip),
            Case {
                trim: true,
                split_tags: true,
                border: 1,
                shape: 2,
                json: AtlasJsonFormat::Array,
                ..Case::new(AtlasLayout::Rows { columns: 4 })
            },
        ]
    });
    println!("compat_sheet corpus: {checked} cases checked");
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

fn props(entries: &[(&str, PropertyValue)]) -> PropertyMap {
    entries.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

/// A sprite built in code for what the Lua API cannot author: slices with several keys (one of
/// them hiding the slice), linked cels with user data, tags added out of order, and typed
/// properties.
fn built_doc() -> Document {
    let mut doc = Document::new("built", 10, 8, ColorMode::Rgba).unwrap();
    for _ in 0..3 {
        doc.add_frame(100).unwrap();
    }
    doc.set_frame_duration(2, 30).unwrap();
    let base = doc.layers()[0].id;
    for f in 0..4usize {
        for i in 0..=f as i32 {
            doc.set_cel_pixel(base, f, 1 + i, 2 + i, Rgba::new(40 * f as u8, 90, 200, 255)).unwrap();
        }
    }
    let grp = doc.add_group_layer("parts", None).unwrap();
    let arm = doc.add_image_layer("arm", Some(grp)).unwrap();
    doc.set_cel_pixel(arm, 0, 8, 1, Rgba::new(250, 10, 10, 255)).unwrap();
    doc.link_cels(arm, &[0, 1, 2]).unwrap();
    doc.layer_mut(arm).unwrap().cels[0].user_data = UserData {
        text: Some("arm cel".into()),
        color: Some(Rgba::new(1, 2, 3, 255)),
        properties: vec![(String::new(), props(&[("w", PropertyValue::Float(0.25))]))],
    };
    doc.layer_mut(arm).unwrap().user_data = UserData {
        text: None,
        color: None,
        properties: vec![
            (
                String::new(),
                props(&[
                    ("n", PropertyValue::Int16(-300)),
                    ("u", PropertyValue::Uint32(70000)),
                    ("d", PropertyValue::Double(2.0 / 3.0)),
                    ("s", PropertyValue::String("x\"y".into())),
                    ("b", PropertyValue::Bool(false)),
                    ("m", PropertyValue::Map(props(&[("z", PropertyValue::Int64(-5_000_000_000))]))),
                ]),
            ),
            ("ext".into(), props(&[("k", PropertyValue::Uint8(9))])),
        ],
    };
    let tl = doc
        .add_frame_tag("tail", 2, 3, PlaybackDirection::Reverse, Rgba::new(1, 2, 3, 255))
        .unwrap();
    doc.tag_mut(tl).unwrap().repeat = 4;
    doc.add_frame_tag("head", 0, 1, PlaybackDirection::Forward, Rgba::new(200, 100, 0, 255))
        .unwrap();
    doc.add_frame_tag("wide", 0, 3, PlaybackDirection::PingPong, Rgba::new(9, 9, 9, 255))
        .unwrap();
    let key = |x: i32, y: i32, w: u32, h: u32| SliceKey { x, y, width: w, height: h, center: None, pivot: None };
    doc.add_slice(Slice {
        id: 0,
        name: "moving".into(),
        color: Rgba::new(0, 0, 255, 255),
        key: key(0, 0, 4, 4),
        key_frame: 0,
        later_keys: vec![
            (1, SliceKey { center: Some((1, 1, 2, 2)), pivot: Some((2, 3)), ..key(2, 1, 5, 5) }),
            (2, key(0, 0, 0, 0)),
            (3, key(3, 3, 2, 2)),
        ],
        user_data: UserData { text: Some("slice text".into()), color: None, properties: Vec::new() },
    })
    .unwrap();
    doc.add_slice(Slice {
        id: 0,
        name: "late".into(),
        color: Rgba::new(0, 0, 0, 0),
        key: key(1, 1, 3, 3),
        key_frame: 2,
        later_keys: Vec::new(),
        user_data: UserData::default(),
    })
    .unwrap();
    doc
}

#[test]
fn built_sprite_sheets_match_aseprite() {
    skip_without_aseprite!();
    let dir = unique_temp_dir();
    let path = dir.join("built.aseprite");
    let built = built_doc();
    std::fs::write(&path, encode_aseprite(&built).unwrap()).unwrap();
    // Compare against our decoding of the file Aseprite reads, so both sides see one document.
    let files = vec![(path.clone(), decode(&path))];
    let (checked, mismatches) = run_cases(&files, |_| {
        let mut cases: Vec<Case> = layouts().into_iter().flat_map(matrix).collect();
        cases.push(Case { scale: 3, ..Case::new(AtlasLayout::HorizontalStrip) });
        cases
    });
    if std::env::var_os("SPRITE_COMPAT_KEEP").is_some() {
        println!("kept {}", path.display());
    } else {
        let _ = std::fs::remove_dir_all(&dir);
    }
    println!("compat_sheet built: {checked} cases checked");
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn selected_frames_tags_and_layers_match_aseprite() {
    skip_without_aseprite!();
    let path = fixtures()
        .into_iter()
        .find(|p| p.file_stem().is_some_and(|s| s == "sheet_mix"))
        .expect("sheet_mix fixture");
    let files = vec![(path.clone(), decode(&path))];
    let (checked, mismatches) = run_cases(&files, |_| {
        let h = Case::new(AtlasLayout::HorizontalStrip);
        let rows = Case { trim: true, ..Case::new(AtlasLayout::Rows { columns: 2 }) };
        vec![
            Case { tag: Some("jump".into()), ..h.clone() },
            Case { tag: Some("short".into()), ..h.clone() },
            Case { tag: Some("walk".into()), split_layers: true, ..rows.clone() },
            Case { frame_range: Some((1, 3)), ..h.clone() },
            Case { frame_range: Some((2, 2)), trim: true, ..h.clone() },
            Case { layers: vec!["inner".into()], ..rows.clone() },
            Case { layers: vec!["hidden".into()], ..h.clone() },
            Case { layers: vec!["inner".into(), "base".into()], ..h.clone() },
            Case { layers: vec!["grp".into()], trim: true, ..h.clone() },
            Case {
                filename_format: Some("{title}-{tag}-{frame01}-{tagframe000}-{layer}-{group}-{extension}-{duration}-{innertag}-{outertag}-{name}".into()),
                split_layers: true,
                ..h.clone()
            },
            Case {
                filename_format: Some("{tag}/{frame} {layer}".into()),
                split_tags: true,
                json: AtlasJsonFormat::Array,
                ..rows
            },
        ]
    });
    println!("compat_sheet selections: {checked} cases checked");
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}
