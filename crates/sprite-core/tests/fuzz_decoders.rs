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
