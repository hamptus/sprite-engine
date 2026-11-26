//! User data (text, color, and typed properties) attached to sprites, layers, cels, tags, slices,
//! tilesets, and tiles. The model mirrors the Aseprite file format so every value round-trips.

use crate::color::Rgba;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Named properties inside one properties map. Sorted by name, which matches how Aseprite writes them.
pub type PropertyMap = BTreeMap<String, PropertyValue>;

/// User data for one object.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UserData {
    pub text: Option<String>,
    pub color: Option<Rgba>,
    /// Properties maps keyed by extension id. The key `""` holds the plain user properties.
    pub properties: Vec<(String, PropertyMap)>,
}

impl UserData {
    /// True when there is no text, no color, and no properties map.
    pub fn is_empty(&self) -> bool {
        self.text.is_none() && self.color.is_none() && self.properties.is_empty()
    }

    /// The properties map for `extension` (`""` for user properties), if present.
    pub fn properties_for(&self, extension: &str) -> Option<&PropertyMap> {
        self.properties
            .iter()
            .find(|(k, _)| k == extension)
            .map(|(_, m)| m)
    }

    /// Looks up one user property (extension `""`) by name.
    pub fn property(&self, name: &str) -> Option<&PropertyValue> {
        self.properties_for("").and_then(|m| m.get(name))
    }
}

/// One typed property value. Covers every type defined by the Aseprite file format.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PropertyValue {
    Bool(bool),
    Int8(i8),
    Uint8(u8),
    Int16(i16),
    Uint16(u16),
    Int32(i32),
    Uint32(u32),
    Int64(i64),
    Uint64(u64),
    /// 16.16 fixed point, stored as its raw 32-bit value.
    Fixed(i32),
    Float(f32),
    Double(f64),
    String(String),
    Point {
        x: i32,
        y: i32,
    },
    Size {
        width: i32,
        height: i32,
    },
    Rect {
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    },
    Vector(Vec<PropertyValue>),
    Map(PropertyMap),
    Uuid([u8; 16]),
}

impl PropertyValue {
    /// The Aseprite property type id for this value.
    pub fn type_id(&self) -> u16 {
        match self {
            Self::Bool(_) => 0x0001,
            Self::Int8(_) => 0x0002,
            Self::Uint8(_) => 0x0003,
            Self::Int16(_) => 0x0004,
            Self::Uint16(_) => 0x0005,
            Self::Int32(_) => 0x0006,
            Self::Uint32(_) => 0x0007,
            Self::Int64(_) => 0x0008,
            Self::Uint64(_) => 0x0009,
            Self::Fixed(_) => 0x000A,
            Self::Float(_) => 0x000B,
            Self::Double(_) => 0x000C,
            Self::String(_) => 0x000D,
            Self::Point { .. } => 0x000E,
            Self::Size { .. } => 0x000F,
            Self::Rect { .. } => 0x0010,
            Self::Vector(_) => 0x0011,
            Self::Map(_) => 0x0012,
            Self::Uuid(_) => 0x0013,
        }
    }
}

/// Floats compare by bit pattern so that every decoded value (including NaN) equals itself,
/// which keeps round-trip comparisons exact and makes `Eq` sound.
impl PartialEq for PropertyValue {
    fn eq(&self, other: &Self) -> bool {
        use PropertyValue::*;
        match (self, other) {
            (Bool(a), Bool(b)) => a == b,
            (Int8(a), Int8(b)) => a == b,
            (Uint8(a), Uint8(b)) => a == b,
            (Int16(a), Int16(b)) => a == b,
            (Uint16(a), Uint16(b)) => a == b,
            (Int32(a), Int32(b)) => a == b,
            (Uint32(a), Uint32(b)) => a == b,
            (Int64(a), Int64(b)) => a == b,
            (Uint64(a), Uint64(b)) => a == b,
            (Fixed(a), Fixed(b)) => a == b,
            (Float(a), Float(b)) => a.to_bits() == b.to_bits(),
            (Double(a), Double(b)) => a.to_bits() == b.to_bits(),
            (String(a), String(b)) => a == b,
            (Point { x: ax, y: ay }, Point { x: bx, y: by }) => ax == bx && ay == by,
            (
                Size {
                    width: aw,
                    height: ah,
                },
                Size {
                    width: bw,
                    height: bh,
                },
            ) => aw == bw && ah == bh,
            (
                Rect {
                    x: ax,
                    y: ay,
                    width: aw,
                    height: ah,
                },
                Rect {
                    x: bx,
                    y: by,
                    width: bw,
                    height: bh,
                },
            ) => ax == bx && ay == by && aw == bw && ah == bh,
            (Vector(a), Vector(b)) => a == b,
            (Map(a), Map(b)) => a == b,
            (Uuid(a), Uuid(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for PropertyValue {}
