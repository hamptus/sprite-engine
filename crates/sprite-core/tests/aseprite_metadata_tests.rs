//! Round-trip tests for `.aseprite` metadata: user data, color profile, external files, cel extra,
//! layer UUIDs, tileset flags, and pass-through of unknown chunks.

use sprite_core::{
    codecs::{
        aseprite::{decode_aseprite, decode_aseprite_with_warnings, encode_aseprite},
        import_any_document, project,
    },
    color::Rgba,
    document::{CelExtra, ColorMode, ColorProfile, Document, ExternalFile, RawChunk},
    tilemap::ExternalTilesetRef,
    userdata::{PropertyMap, PropertyValue, UserData},
};
use std::path::PathBuf;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/aseprite")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn reencode(doc: &Document) -> Document {
    let bytes = encode_aseprite(doc).expect("encode");
    let (doc2, warnings) = decode_aseprite_with_warnings("re", &bytes).expect("decode re-encoded");
    assert!(
        warnings.is_empty(),
        "unexpected warnings on re-decode: {warnings:?}"
    );
    doc2
}

/// Splits an `.aseprite` file into frames of `(chunk_type, payload)`.
fn chunks_by_frame(bytes: &[u8]) -> Vec<Vec<(u16, Vec<u8>)>> {
    let u16_at = |p: usize| u16::from_le_bytes([bytes[p], bytes[p + 1]]);
    let u32_at =
        |p: usize| u32::from_le_bytes([bytes[p], bytes[p + 1], bytes[p + 2], bytes[p + 3]]);
    let frames = u16_at(6) as usize;
    let mut out = Vec::new();
    let mut pos = 128;
    for _ in 0..frames {
        let frame_len = u32_at(pos) as usize;
        let count = u32_at(pos + 12) as usize;
        let mut q = pos + 16;
        let mut chunks = Vec::new();
        for _ in 0..count {
            let size = u32_at(q) as usize;
            chunks.push((u16_at(q + 4), bytes[q + 6..q + size].to_vec()));
            q += size;
        }
        out.push(chunks);
        pos += frame_len;
    }
    out
}

/// Inserts a raw chunk at the end of frame `frame`, fixing up the frame and file sizes and counts.
fn insert_chunk(bytes: &[u8], frame: usize, chunk_type: u16, payload: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    let u32_at = |b: &[u8], p: usize| u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]]);
    let mut pos = 128;
    for _ in 0..frame {
        pos += u32_at(&out, pos) as usize;
    }
    let frame_len = u32_at(&out, pos) as usize;
    let mut chunk = Vec::new();
    chunk.extend_from_slice(&((6 + payload.len()) as u32).to_le_bytes());
    chunk.extend_from_slice(&chunk_type.to_le_bytes());
    chunk.extend_from_slice(payload);
    out.splice(pos + frame_len..pos + frame_len, chunk.iter().copied());
    let new_frame_len = (frame_len + chunk.len()) as u32;
    out[pos..pos + 4].copy_from_slice(&new_frame_len.to_le_bytes());
    let old_count = u16::from_le_bytes([out[pos + 6], out[pos + 7]]) + 1;
    out[pos + 6..pos + 8].copy_from_slice(&old_count.to_le_bytes());
    let new_count = u32_at(&out, pos + 12) + 1;
    out[pos + 12..pos + 16].copy_from_slice(&new_count.to_le_bytes());
    let file_len = out.len() as u32;
    out[0..4].copy_from_slice(&file_len.to_le_bytes());
    out
}

fn ud(text: &str, color: Rgba, props: &[(&str, PropertyValue)]) -> UserData {
    let map: PropertyMap = props
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    UserData {
        text: Some(text.into()),
        color: Some(color),
        properties: vec![(String::new(), map)],
    }
}

fn two_frame_doc() -> Document {
    let mut doc = Document::new("meta", 8, 8, ColorMode::Rgba).unwrap();
    doc.add_frame(100).unwrap();
    doc
}

fn first_layer_id(doc: &Document) -> u32 {
    doc.layers()[0].id
}

#[test]
fn user_data_roundtrips_on_every_object() {
    let (doc, warnings) =
        decode_aseprite_with_warnings("user_data", &fixture("user_data.aseprite")).expect("decode");
    assert!(warnings.is_empty(), "warnings: {warnings:?}");

    // What Aseprite 1.3.18 actually wrote (verified by dumping the chunks): ints are stored in
    // the smallest type that fits, so 42 and 3 are int8.
    assert_eq!(
        doc.user_data,
        ud(
            "sprite text",
            Rgba::new(10, 20, 30, 255),
            &[
                ("hp", PropertyValue::Int8(42)),
                ("kind", PropertyValue::String("hero".into())),
            ]
        )
    );
    let art = doc
        .layers()
        .iter()
        .find(|l| l.name == "art")
        .expect("art layer");
    assert_eq!(
        art.user_data,
        ud(
            "layer text",
            Rgba::new(200, 0, 0, 255),
            &[("solid", PropertyValue::Bool(true))]
        )
    );
    assert_eq!(
        art.cels[0].user_data,
        ud(
            "cel text",
            Rgba::new(0, 200, 0, 255),
            &[("weight", PropertyValue::Double(1.5))]
        )
    );
    let map_layer = doc
        .layers()
        .iter()
        .find(|l| l.name == "map")
        .expect("map layer");
    assert!(map_layer.user_data.is_empty());
    assert_eq!(
        doc.tags()[0].user_data,
        ud(
            "tag text",
            Rgba::new(0, 0, 200, 255),
            &[("loop", PropertyValue::Bool(true))]
        )
    );
    assert_eq!(doc.tags()[0].color, Rgba::new(0, 0, 200, 255));
    assert_eq!(
        doc.slices()[0].user_data,
        ud(
            "slice text",
            Rgba::new(100, 100, 0, 255),
            &[("damage", PropertyValue::Int8(3))]
        )
    );
    assert_eq!(doc.slices()[0].color, Rgba::new(100, 100, 0, 255));
    assert_eq!(
        doc.tilesets()[0].user_data,
        ud(
            "tileset text",
            Rgba::new(0, 100, 100, 255),
            &[("biome", PropertyValue::String("forest".into()))]
        )
    );
    // Both tiles were followed by empty user data chunks, which normalize to nothing.
    assert!(doc.tilesets()[0].tile_user_data.is_empty());

    // Every value type the fixture set is present.
    let mut types = std::collections::BTreeSet::new();
    let all = [
        &doc.user_data,
        &art.user_data,
        &art.cels[0].user_data,
        &doc.tags()[0].user_data,
        &doc.slices()[0].user_data,
        &doc.tilesets()[0].user_data,
    ];
    for u in all {
        for (_, map) in &u.properties {
            for v in map.values() {
                types.insert(v.type_id());
            }
        }
    }
    assert_eq!(
        types.into_iter().collect::<Vec<_>>(),
        vec![0x01, 0x02, 0x0C, 0x0D]
    );

    let doc2 = reencode(&doc);
    assert_eq!(doc2.user_data, doc.user_data);
    for (a, b) in doc.layers().iter().zip(doc2.layers()) {
        assert_eq!(a.user_data, b.user_data, "layer {}", a.name);
        for (ca, cb) in a.cels.iter().zip(&b.cels) {
            assert_eq!(ca.user_data, cb.user_data, "cel on {}", a.name);
        }
    }
    assert_eq!(doc2.tags()[0].user_data, doc.tags()[0].user_data);
    assert_eq!(doc2.slices()[0].user_data, doc.slices()[0].user_data);
    assert_eq!(doc2.tilesets()[0].user_data, doc.tilesets()[0].user_data);
    assert_eq!(doc2.tags()[0].color, doc.tags()[0].color);
    assert_eq!(doc2.slices()[0].color, doc.slices()[0].color);
}

#[test]
fn every_property_type_roundtrips() {
    let mut inner = PropertyMap::new();
    inner.insert("deep".into(), PropertyValue::Uint16(7));
    inner.insert(
        "deeper".into(),
        PropertyValue::Map(
            [("x".to_string(), PropertyValue::Int64(-1))]
                .into_iter()
                .collect(),
        ),
    );
    let values = vec![
        ("bool", PropertyValue::Bool(false)),
        ("i8", PropertyValue::Int8(-5)),
        ("u8", PropertyValue::Uint8(250)),
        ("i16", PropertyValue::Int16(-30000)),
        ("u16", PropertyValue::Uint16(60000)),
        ("i32", PropertyValue::Int32(-2_000_000_000)),
        ("u32", PropertyValue::Uint32(4_000_000_000)),
        ("i64", PropertyValue::Int64(i64::MIN)),
        ("u64", PropertyValue::Uint64(u64::MAX)),
        ("fixed", PropertyValue::Fixed(0x0001_8000)),
        ("float", PropertyValue::Float(-0.25)),
        ("double", PropertyValue::Double(std::f64::consts::PI)),
        ("string", PropertyValue::String("héllo 世界".into())),
        ("point", PropertyValue::Point { x: -3, y: 9 }),
        (
            "size",
            PropertyValue::Size {
                width: 16,
                height: 32,
            },
        ),
        (
            "rect",
            PropertyValue::Rect {
                x: 1,
                y: 2,
                width: 3,
                height: 4,
            },
        ),
        (
            "vec_same",
            PropertyValue::Vector(vec![PropertyValue::Int32(1), PropertyValue::Int32(2)]),
        ),
        (
            "vec_mixed",
            PropertyValue::Vector(vec![
                PropertyValue::Bool(true),
                PropertyValue::String("s".into()),
                PropertyValue::Vector(vec![PropertyValue::Uint8(1)]),
            ]),
        ),
        ("vec_empty", PropertyValue::Vector(Vec::new())),
        ("map", PropertyValue::Map(inner)),
        ("uuid", PropertyValue::Uuid([0xAB; 16])),
    ];
    let mut doc = two_frame_doc();
    let mut data = ud("all", Rgba::new(1, 2, 3, 4), &values);
    let mut ext = PropertyMap::new();
    ext.insert("attached".into(), PropertyValue::Bool(true));
    data.properties.push(("publisher/Extension".into(), ext));
    doc.user_data = data.clone();
    let id = first_layer_id(&doc);
    doc.layer_mut(id).unwrap().user_data = data.clone();

    let doc2 = reencode(&doc);
    assert_eq!(doc2.user_data, data);
    assert_eq!(doc2.layers()[0].user_data, data);
    // The extension key needed an external files entry of kind 2.
    assert!(doc2
        .external_files
        .iter()
        .any(|f| f.kind == 2 && f.name == "publisher/Extension"));
}

#[test]
fn color_profile_roundtrips() {
    let doc = decode_aseprite("user_data", &fixture("user_data.aseprite")).unwrap();
    assert_eq!(doc.color_profile, Some(ColorProfile::srgb()));
    assert_eq!(reencode(&doc).color_profile, Some(ColorProfile::srgb()));

    let mut doc = two_frame_doc();
    let icc = ColorProfile {
        profile_type: 2,
        flags: 1,
        fixed_gamma: 0x0002_3333,
        icc: (0..=255u8).collect(),
    };
    doc.color_profile = Some(icc.clone());
    assert_eq!(reencode(&doc).color_profile, Some(icc));
}

#[test]
fn layer_uuid_roundtrips() {
    let mut doc = two_frame_doc();
    doc.add_image_layer("second", None).unwrap();
    let ids: Vec<u32> = doc.layers().iter().map(|l| l.id).collect();
    for (i, id) in ids.into_iter().enumerate() {
        doc.layer_mut(id).unwrap().uuid = Some([i as u8 + 1; 16]);
    }
    let bytes = encode_aseprite(&doc).unwrap();
    let header_flags = u32::from_le_bytes([bytes[14], bytes[15], bytes[16], bytes[17]]);
    assert_eq!(
        header_flags & 4,
        4,
        "header flag 4 must be set when layers have UUIDs"
    );
    let doc2 = decode_aseprite("uuid", &bytes).unwrap();
    let got: Vec<_> = doc2.layers().iter().map(|l| l.uuid).collect();
    assert_eq!(got, vec![Some([1; 16]), Some([2; 16])]);

    // Without UUIDs the flag stays clear.
    let plain = encode_aseprite(&two_frame_doc()).unwrap();
    assert_eq!(
        u32::from_le_bytes([plain[14], plain[15], plain[16], plain[17]]) & 4,
        0
    );
}

#[test]
fn unknown_chunk_is_preserved_byte_for_byte() {
    let doc = two_frame_doc();
    let bytes = encode_aseprite(&doc).unwrap();
    let payload: Vec<u8> = (0..37u8).map(|b| b.wrapping_mul(13)).collect();
    let patched = insert_chunk(&bytes, 1, 0x2FFF, &payload);

    let (decoded, warnings) = decode_aseprite_with_warnings("raw", &patched).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        decoded.unknown_chunks,
        vec![RawChunk {
            frame: 1,
            chunk_type: 0x2FFF,
            data: payload.clone()
        }]
    );

    let out = encode_aseprite(&decoded).unwrap();
    let frames = chunks_by_frame(&out);
    assert!(!frames[0].iter().any(|(t, _)| *t == 0x2FFF));
    let found: Vec<_> = frames[1].iter().filter(|(t, _)| *t == 0x2FFF).collect();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].1, payload);
    // Written after the known chunks of that frame.
    assert_eq!(frames[1].last().map(|(t, _)| *t), Some(0x2FFF));
}

#[test]
fn user_data_after_unknown_chunk_stays_with_it() {
    let bytes = encode_aseprite(&two_frame_doc()).unwrap();
    let raw = insert_chunk(&bytes, 1, 0x2FFE, &[9, 9]);
    let ud_payload = [1u8, 0, 0, 0, 2, 0, b'h', b'i'];
    let patched = insert_chunk(&raw, 1, 0x2020, &ud_payload);
    let (decoded, warnings) = decode_aseprite_with_warnings("raw", &patched).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(decoded.unknown_chunks.len(), 2);
    let out = encode_aseprite(&decoded).unwrap();
    let frames = chunks_by_frame(&out);
    let n = frames[1].len();
    assert_eq!(frames[1][n - 2], (0x2FFE, vec![9, 9]));
    assert_eq!(frames[1][n - 1], (0x2020, ud_payload.to_vec()));
}

#[test]
fn unattached_user_data_warns() {
    let bytes = encode_aseprite(&two_frame_doc()).unwrap();
    // A user data chunk at the start of frame 1 follows no object in that frame.
    let frames = chunks_by_frame(&bytes);
    assert!(frames[1].is_empty(), "frame 1 of a blank doc has no chunks");
    let patched = insert_chunk(&bytes, 1, 0x2020, &[1, 0, 0, 0, 1, 0, b'x']);
    let (_, warnings) = decode_aseprite_with_warnings("w", &patched).unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].to_lowercase().contains("user data"),
        "{warnings:?}"
    );
}

#[test]
fn cel_extra_external_files_and_tileset_fields_roundtrip() {
    let mut doc = two_frame_doc();
    let (_, ts_id) = doc.add_tilemap_layer("map", 4, 4, None).unwrap();
    doc.external_files = vec![
        ExternalFile {
            id: 1,
            kind: 0,
            name: "pal.aseprite".into(),
        },
        ExternalFile {
            id: 2,
            kind: 1,
            name: "tiles.aseprite".into(),
        },
    ];
    let extra = CelExtra {
        flags: 1,
        precise_x: 0x0001_8000,
        precise_y: -0x0000_4000,
        width: 0x0008_0000,
        height: 0x0008_0000,
    };
    let id = first_layer_id(&doc);
    let layer = doc.layer_mut(id).unwrap();
    layer.cels[1].extra = Some(extra);
    layer.cels[1].user_data.text = Some("second cel".into());
    {
        let ts = doc.tileset_mut(ts_id).unwrap();
        ts.flags = 4 | 8 | 32;
        ts.base_index = 0;
        ts.external = Some(ExternalTilesetRef {
            file_id: 2,
            tileset_id: 5,
        });
        ts.tile_user_data = vec![
            UserData::default(),
            UserData {
                text: Some("t1".into()),
                ..Default::default()
            },
        ];
        let tile = ts.tiles[0].clone();
        ts.tiles.push(tile);
    }

    let doc2 = reencode(&doc);
    assert_eq!(doc2.external_files, doc.external_files);
    assert_eq!(doc2.layers()[0].cels[1].extra, Some(extra));
    assert_eq!(doc2.layers()[0].cels[0].extra, None);
    assert_eq!(
        doc2.layers()[0].cels[1].user_data.text.as_deref(),
        Some("second cel")
    );
    let ts = &doc2.tilesets()[0];
    assert_eq!(ts.flags & !3, 4 | 8 | 32);
    assert_eq!(ts.base_index, 0);
    assert_eq!(
        ts.external,
        Some(ExternalTilesetRef {
            file_id: 2,
            tileset_id: 5
        })
    );
    assert_eq!(ts.tile_user_data, doc.tilesets()[0].tile_user_data);
}

#[test]
fn unicode_names_roundtrip() {
    let doc = decode_aseprite("unicode_names", &fixture("unicode_names.aseprite")).unwrap();
    let names: Vec<_> = doc.layers().iter().map(|l| l.name.clone()).collect();
    assert_eq!(
        names,
        vec!["Capa ñandú 背景".to_string(), "Слой ö".to_string()]
    );
    assert_eq!(doc.tags()[0].name, "走る café");
    let doc2 = reencode(&doc);
    let names2: Vec<_> = doc2.layers().iter().map(|l| l.name.clone()).collect();
    assert_eq!(names2, names);
    assert_eq!(doc2.tags()[0].name, "走る café");
}

#[test]
fn durations_roundtrip() {
    let doc = decode_aseprite("durations", &fixture("durations.aseprite")).unwrap();
    let ms: Vec<_> = doc.frames().iter().map(|f| f.duration_ms).collect();
    assert_eq!(ms, vec![10, 100, 65535]);
    let ms2: Vec<_> = reencode(&doc)
        .frames()
        .iter()
        .map(|f| f.duration_ms)
        .collect();
    assert_eq!(ms2, ms);
}

#[test]
fn old_project_json_without_metadata_fields_still_loads() {
    let doc = decode_aseprite("user_data", &fixture("user_data.aseprite")).unwrap();
    let mut json: serde_json::Value = serde_json::to_value(&doc).unwrap();
    fn strip(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(map) => {
                for key in [
                    "user_data",
                    "color_profile",
                    "external_files",
                    "unknown_chunks",
                    "uuid",
                    "extra",
                    "flags",
                    "base_index",
                    "external",
                    "tile_user_data",
                ] {
                    map.remove(key);
                }
                for child in map.values_mut() {
                    strip(child);
                }
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut json);
    let bytes = serde_json::to_vec(&json).unwrap();
    let loaded = project::load_project_bytes(&bytes).expect("old project bytes load");
    assert!(loaded.user_data.is_empty());
    assert_eq!(loaded.tilesets()[0].flags, 4);
    assert_eq!(loaded.tilesets()[0].base_index, 1);

    // And the full document survives the project codec unchanged.
    let saved = project::save_project_bytes(&doc).unwrap();
    assert_eq!(project::load_project_bytes(&saved).unwrap(), doc);
}

#[test]
fn import_any_document_returns_warnings() {
    let (doc, warnings) =
        import_any_document("user_data.aseprite", &fixture("user_data.aseprite")).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(doc.user_data.text.as_deref(), Some("sprite text"));
}

mod compat;

/// Aseprite itself reads the user data we write: re-encode the fixture and print every object's
/// user data from a Lua script.
#[test]
fn aseprite_reads_reencoded_user_data() {
    skip_without_aseprite!();
    let doc = decode_aseprite("user_data", &fixture("user_data.aseprite")).unwrap();
    let dir = std::env::temp_dir().join(format!("sprite-meta-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("reencoded.aseprite");
    std::fs::write(&file, encode_aseprite(&doc).unwrap()).unwrap();
    let script = dir.join("dump.lua");
    std::fs::write(
        &script,
        r#"
local s = app.open(app.params.file)
local function c(x) return x.red .. "," .. x.green .. "," .. x.blue .. "," .. x.alpha end
print("sprite", s.data, c(s.color), s.properties.kind, s.properties.hp)
local l = s.layers[1]
print("layer", l.name, l.data, c(l.color), tostring(l.properties.solid))
local cel = l:cel(1)
print("cel", cel.data, c(cel.color), cel.properties.weight)
print("tag", s.tags[1].data, c(s.tags[1].color), tostring(s.tags[1].properties.loop))
print("slice", s.slices[1].data, c(s.slices[1].color), s.slices[1].properties.damage)
local ts = s.layers[2].tileset
print("tileset", ts.data, c(ts.color), ts.properties.biome)
"#,
    )
    .unwrap();
    let out = std::process::Command::new(compat::aseprite_bin().unwrap())
        .arg("-b")
        .arg("--script-param")
        .arg(format!("file={}", file.display()))
        .arg("--script")
        .arg(&script)
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let stdout = String::from_utf8_lossy(&out.stdout).replace('\t', " ");
    let lines: Vec<&str> = stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(
        lines,
        vec![
            "sprite sprite text 10,20,30,255 hero 42",
            "layer art layer text 200,0,0,255 true",
            "cel cel text 0,200,0,255 1.5",
            "tag tag text 0,0,200,255 true",
            "slice slice text 100,100,0,255 3",
            "tileset tileset text 0,100,100,255 forest",
        ],
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
