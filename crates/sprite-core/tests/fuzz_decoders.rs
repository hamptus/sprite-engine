//! Deterministic robustness tests for the binary decoders: truncated and corrupted inputs must
//! return structured errors (or decode), never panic.

mod compat;

use sprite_core::{
    codecs::{
        aseprite::decode_aseprite,
        gif_codec::{decode_gif, encode_gif, GifExportOptions},
        png_atlas::{decode_png_canvas, encode_png_canvas},
    },
    error::SpriteError,
};
use std::panic::{catch_unwind, AssertUnwindSafe};

const CORRUPTIONS_PER_INPUT: usize = 2_000;
const TRUNCATION_STEP: usize = 7;

struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

type Inputs = Vec<(String, Vec<u8>)>;

type Decoder = fn(&[u8]) -> Result<(), SpriteError>;

fn ase(bytes: &[u8]) -> Result<(), SpriteError> {
    decode_aseprite("fuzz", bytes).map(|_| ())
}

fn gif(bytes: &[u8]) -> Result<(), SpriteError> {
    decode_gif("fuzz", bytes).map(|_| ())
}

fn png(bytes: &[u8]) -> Result<(), SpriteError> {
    decode_png_canvas(bytes).map(|_| ())
}

fn aseprite_inputs() -> Inputs {
    let files = compat::fixtures();
    assert!(!files.is_empty(), "no .aseprite fixtures found");
    files
        .into_iter()
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read(&p).unwrap())
        })
        .collect()
}

/// GIF and PNG inputs produced by our own encoders from a few fixtures.
fn image_inputs() -> (Inputs, Inputs) {
    let mut gifs = Vec::new();
    let mut pngs = Vec::new();
    for (name, bytes) in aseprite_inputs() {
        if ![
            "tags_directions.aseprite",
            "opacity.aseprite",
            "indexed.aseprite",
            "durations.aseprite",
        ]
        .contains(&name.as_str())
        {
            continue;
        }
        let doc = decode_aseprite(&name, &bytes).unwrap();
        let opts = GifExportOptions {
            scale: 1,
            repeat_infinite: true,
            tag_id: None,
        };
        gifs.push((name.clone(), encode_gif(&doc, &opts).unwrap()));
        pngs.push((
            name,
            encode_png_canvas(&doc.composite_frame(0, false), 1).unwrap(),
        ));
    }
    assert_eq!(gifs.len(), 4);
    (gifs, pngs)
}

fn check_truncations(label: &str, inputs: &[(String, Vec<u8>)], decode: Decoder) {
    let mut failures = Vec::new();
    for (name, bytes) in inputs {
        assert!(
            decode(bytes).is_ok(),
            "{label} {name}: the untruncated input must decode"
        );
        for len in (0..bytes.len()).step_by(TRUNCATION_STEP) {
            match catch_unwind(AssertUnwindSafe(|| decode(&bytes[..len]))) {
                Ok(Err(_)) => {}
                Ok(Ok(())) => {
                    failures.push(format!("{name}: prefix {len}/{} decoded Ok", bytes.len()))
                }
                Err(_) => failures.push(format!("{name}: prefix {len}/{} panicked", bytes.len())),
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{label}: {} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn check_corruptions(label: &str, inputs: &[(String, Vec<u8>)], decode: Decoder) {
    let mut rng = XorShift(42);
    let mut failures = Vec::new();
    for (name, bytes) in inputs {
        for _ in 0..CORRUPTIONS_PER_INPUT {
            let r = rng.next();
            let pos = (r % bytes.len() as u64) as usize;
            // Flip one bit, or replace the byte with a random nonzero XOR mask.
            let mask = if r & (1 << 40) == 0 {
                1u8 << ((r >> 32) % 8)
            } else {
                ((r >> 48) as u8).max(1)
            };
            let mut corrupted = bytes.clone();
            corrupted[pos] ^= mask;
            if catch_unwind(AssertUnwindSafe(|| decode(&corrupted))).is_err() {
                failures.push(format!("{name}: byte {pos} ^= 0x{mask:02X} panicked"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{label}: {} panics:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn truncated_files_return_errors() {
    check_truncations("aseprite", &aseprite_inputs(), ase);
}

#[test]
fn bit_flipped_files_never_panic() {
    check_corruptions("aseprite", &aseprite_inputs(), ase);
}

#[test]
fn truncated_gifs_return_errors() {
    check_truncations("gif", &image_inputs().0, gif);
}

#[test]
fn bit_flipped_gifs_never_panic() {
    check_corruptions("gif", &image_inputs().0, gif);
}

#[test]
fn truncated_pngs_return_errors() {
    check_truncations("png", &image_inputs().1, png);
}

#[test]
fn bit_flipped_pngs_never_panic() {
    check_corruptions("png", &image_inputs().1, png);
}

#[test]
fn oversized_header_rejected() {
    let mut header = vec![0u8; 128];
    header[0..4].copy_from_slice(&128u32.to_le_bytes());
    header[4..6].copy_from_slice(&0xA5E0u16.to_le_bytes());
    header[6..8].copy_from_slice(&1u16.to_le_bytes());
    header[8..10].copy_from_slice(&5000u16.to_le_bytes());
    header[10..12].copy_from_slice(&5000u16.to_le_bytes());
    header[12..14].copy_from_slice(&32u16.to_le_bytes());
    assert_eq!(
        decode_aseprite("big", &header).unwrap_err(),
        SpriteError::InvalidDimensions {
            width: 5000,
            height: 5000
        }
    );
}

/// Builds a one-frame 32-bit `.aseprite` file with one image layer and one compressed image cel
/// that declares `cel_w` x `cel_h` pixels but carries `zlib_payload` as its pixel data.
fn ase_with_cel(cel_w: u16, cel_h: u16, zlib_payload: &[u8]) -> Vec<u8> {
    fn chunk(kind: u16, data: &[u8]) -> Vec<u8> {
        let mut c = Vec::new();
        c.extend_from_slice(&(data.len() as u32 + 6).to_le_bytes());
        c.extend_from_slice(&kind.to_le_bytes());
        c.extend_from_slice(data);
        c
    }
    let mut layer = Vec::new();
    layer.extend_from_slice(&3u16.to_le_bytes()); // visible + editable
    layer.extend_from_slice(&[0u8; 10]); // type, child level, default w/h, blend
    layer.push(255); // opacity
    layer.extend_from_slice(&[0u8; 3]);
    layer.extend_from_slice(&1u16.to_le_bytes());
    layer.push(b'L');
    let mut cel = Vec::new();
    cel.extend_from_slice(&[0u8; 6]); // layer index, x, y
    cel.push(255); // opacity
    cel.extend_from_slice(&2u16.to_le_bytes()); // compressed image
    cel.extend_from_slice(&[0u8; 7]); // z-index, reserved
    cel.extend_from_slice(&cel_w.to_le_bytes());
    cel.extend_from_slice(&cel_h.to_le_bytes());
    cel.extend_from_slice(zlib_payload);
    let chunks = [chunk(0x2004, &layer), chunk(0x2005, &cel)].concat();

    let mut frame = Vec::new();
    frame.extend_from_slice(&(16 + chunks.len() as u32).to_le_bytes());
    frame.extend_from_slice(&0xF1FAu16.to_le_bytes());
    frame.extend_from_slice(&2u16.to_le_bytes());
    frame.extend_from_slice(&100u16.to_le_bytes());
    frame.extend_from_slice(&[0u8; 2]);
    frame.extend_from_slice(&2u32.to_le_bytes());
    frame.extend_from_slice(&chunks);

    let mut header = vec![0u8; 128];
    header[0..4].copy_from_slice(&(128 + frame.len() as u32).to_le_bytes());
    header[4..6].copy_from_slice(&0xA5E0u16.to_le_bytes());
    header[6..8].copy_from_slice(&1u16.to_le_bytes());
    header[8..10].copy_from_slice(&8u16.to_le_bytes());
    header[10..12].copy_from_slice(&8u16.to_le_bytes());
    header[12..14].copy_from_slice(&32u16.to_le_bytes());
    header[14..18].copy_from_slice(&1u32.to_le_bytes());
    header[18..20].copy_from_slice(&100u16.to_le_bytes());
    header[34] = 1;
    header[35] = 1;
    [header, frame].concat()
}

fn zlib(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

#[test]
fn cel_inflating_to_its_declared_size_decodes() {
    let pixels: Vec<u8> = (0..2 * 2).flat_map(|i| [200, i as u8, 0, 255]).collect();
    let doc = decode_aseprite("exact", &ase_with_cel(2, 2, &zlib(&pixels))).unwrap();
    let layer = doc.layers()[0].id;
    let buf = doc.cel_image_buffer(layer, 0).unwrap().unwrap();
    assert_eq!(buf.get_pixel(1, 1).to_array(), [200, 3, 0, 255]);
}

#[test]
fn cel_inflating_past_its_declared_size_is_rejected() {
    // One extra byte past 2x2 RGBA.
    let err = decode_aseprite("long", &ase_with_cel(2, 2, &zlib(&[7u8; 17]))).unwrap_err();
    assert!(matches!(&err, SpriteError::CodecError { message, .. } if message.contains("inflates past")), "{err:?}");
}

#[test]
fn small_cel_with_zlib_bomb_fails_fast() {
    // 256 MiB of zeros compresses to about 256 KB. A 2x2 cel expects 16 bytes, so the decoder
    // allocates 17 bytes and stops reading at the 17th instead of inflating the whole stream.
    let bomb = zlib(&vec![0u8; 256 * 1024 * 1024]);
    assert!(bomb.len() < 1024 * 1024);
    let bytes = ase_with_cel(2, 2, &bomb);
    let started = std::time::Instant::now();
    let err = decode_aseprite("bomb", &bytes).unwrap_err();
    assert!(matches!(&err, SpriteError::CodecError { message, .. } if message.contains("inflates past")), "{err:?}");
    // Inflating all 256 MiB takes far longer than this even in a debug build.
    assert!(started.elapsed() < std::time::Duration::from_millis(1000), "{:?}", started.elapsed());
}
