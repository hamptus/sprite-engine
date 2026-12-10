//! Structural operations: layers, frames, cels, tags, and user data.

use crate::{
    error::{EngineError, ErrorCode},
    ops::{LayerKindSpec, ObjectRef, Op},
    refs::{find_tag, resolve_color, resolve_frame, resolve_frames, resolve_layer, LayerRef, Target},
    session::CreatedRef,
};
use sprite_core::{
    blend::BlendMode,
    color::Rgba,
    document::{Document, LayerId, LayerKind},
    userdata::{PropertyMap, PropertyValue, UserData},
};

pub(super) fn apply(doc: &mut Document, op: &Op, created: &mut Vec<CreatedRef>) -> Result<(), EngineError> {
    match op {
        Op::AddLayer {
            name,
            kind,
            parent,
            index,
        } => add_layer(doc, name, *kind, parent.as_ref(), *index, created),
        Op::RenameLayer { layer, name } => {
            let id = resolve_layer(doc, layer)?;
            Ok(doc.rename_layer(id, name.clone())?)
        }
        Op::DeleteLayer { layer } => {
            let id = resolve_layer(doc, layer)?;
            Ok(doc.delete_layer(id)?)
        }
        Op::MoveLayer {
            layer,
            index,
            parent,
            to_root,
        } => move_layer(doc, layer, *index, parent.as_ref(), *to_root),
        Op::SetLayer {
            layer,
            visible,
            opacity,
            blend_mode,
            locked,
        } => {
            let id = resolve_layer(doc, layer)?;
            let (is_group, name) = layer_info(doc, id)?;
            if is_group && opacity.is_some_and(|o| o != 255) {
                return Err(EngineError::invalid(format!(
                    "Layer '{name}' is a group layer; group opacity is always 255 because Aseprite ignores it. Set opacity on the layers inside the group instead"
                )));
            }
            let mode = blend_mode.map(BlendMode::from);
            if is_group && mode.is_some_and(|m| m != BlendMode::Normal) {
                return Err(EngineError::invalid(format!(
                    "Layer '{name}' is a group layer; group blend mode is always normal because Aseprite ignores it. Set the blend mode on the layers inside the group instead"
                )));
            }
            if let Some(v) = visible {
                doc.set_layer_visible(id, *v)?;
            }
            if let Some(o) = opacity {
                doc.set_layer_opacity(id, *o)?;
            }
            if let Some(m) = mode {
                doc.set_layer_blend_mode(id, m)?;
            }
            if let Some(l) = locked {
                doc.set_layer_locked(id, *l)?;
            }
            Ok(())
        }
        Op::DuplicateLayer { layer } => {
            let id = resolve_layer(doc, layer)?;
            let (is_group, name) = layer_info(doc, id)?;
            if is_group {
                return Err(EngineError::new(
                    ErrorCode::IncompatibleLayer,
                    format!("Layer '{name}' is a group; duplicating groups is not supported, duplicate the layers inside it"),
                ));
            }
            let new_id = doc.duplicate_layer(id)?;
            push_layer(doc, new_id, created);
            Ok(())
        }
        Op::MergeDown { layer } => merge_down(doc, layer),
        Op::Flatten {} => {
            let id = doc.flatten_visible_layers()?;
            push_layer(doc, id, created);
            Ok(())
        }
        Op::AddFrame {
            after,
            duration_ms,
            copy,
        } => add_frame(doc, *after, *duration_ms, *copy, created),
        Op::DeleteFrame { frames } => {
            let frames = resolve_frames(doc, frames)?;
            if frames.len() >= doc.frame_count() {
                return Err(EngineError::invalid("Cannot delete every frame; at least one frame must remain"));
            }
            for f in frames.into_iter().rev() {
                doc.delete_frame(f)?;
            }
            Ok(())
        }
        Op::SetFrameDuration { frames, duration_ms } => {
            if *duration_ms == 0 {
                return Err(EngineError::invalid("duration_ms must be at least 1"));
            }
            for f in resolve_frames(doc, frames)? {
                doc.set_frame_duration(f, *duration_ms)?;
            }
            Ok(())
        }
        Op::LinkCels { layer, frames } => {
            let id = resolve_layer(doc, layer)?;
            let frames = resolve_frames(doc, frames)?;
            if frames.len() < 2 {
                return Err(EngineError::invalid("link_cels needs at least two different frames"));
            }
            require_cels(doc, id)?;
            Ok(doc.link_cels(id, &frames)?)
        }
        Op::UnlinkCel { target } => {
            let (id, frame) = resolve_target(doc, target)?;
            Ok(doc.unlink_cel(id, frame)?)
        }
        Op::SetCel {
            target,
            opacity,
            x,
            y,
            z_index,
        } => {
            let (id, frame) = resolve_target(doc, target)?;
            let offset = if x.is_some() || y.is_some() {
                let cel = doc
                    .cel(id, frame)
                    .ok_or_else(|| EngineError::internal("cel missing after target check"))?;
                Some((x.unwrap_or(cel.x), y.unwrap_or(cel.y)))
            } else {
                None
            };
            Ok(doc.set_cel_properties(id, frame, *opacity, *z_index, offset)?)
        }
        Op::ClearCel { target } => {
            let (id, frame) = resolve_target(doc, target)?;
            Ok(doc.clear_cel(id, frame)?)
        }
        Op::AddTag {
            name,
            from,
            to,
            direction,
            repeat,
            color,
        } => {
            if doc.tags().iter().any(|t| &t.name == name) {
                return Err(EngineError::invalid(format!("A tag named '{name}' already exists")));
            }
            if from > to {
                return Err(EngineError::invalid(format!("Tag range {from}..={to} is reversed")));
            }
            resolve_frame(doc, *to)?;
            let color = match color {
                Some(c) => resolve_color(doc, c)?,
                None => Rgba::BLACK,
            };
            let id = doc.add_frame_tag(name.clone(), *from, *to, (*direction).into(), color)?;
            if let Some(tag) = doc.tag_mut(id) {
                tag.repeat = *repeat;
            }
            created.push(CreatedRef::Tag { id, name: name.clone() });
            Ok(())
        }
        Op::RemoveTag { name } => {
            let id = find_tag(doc, name)?.id;
            doc.remove_frame_tag(id);
            Ok(())
        }
        Op::SetUserData {
            object,
            text,
            color,
            properties,
        } => {
            let color = color.as_ref().map(|c| resolve_color(doc, c)).transpose()?;
            let properties = properties.as_ref().map(json_to_properties).transpose()?;
            edit_user_data(doc, object, |ud| {
                if let Some(t) = text {
                    ud.text = (!t.is_empty()).then(|| t.clone());
                }
                if let Some(c) = color {
                    ud.color = (c.a != 0).then_some(c);
                }
                if let Some(map) = properties {
                    ud.properties.retain(|(ext, _)| !ext.is_empty());
                    if !map.is_empty() {
                        ud.properties.insert(0, (String::new(), map));
                    }
                }
            })
        }
        other => Err(EngineError::internal(format!("'{}' is not a structural operation", other.name()))),
    }
}

fn layer_info(doc: &Document, id: LayerId) -> Result<(bool, String), EngineError> {
    let layer = doc
        .layer(id)
        .ok_or_else(|| EngineError::internal(format!("resolved layer {id} is missing")))?;
    Ok((layer.kind == LayerKind::Group, layer.name.clone()))
}

fn push_layer(doc: &Document, id: LayerId, created: &mut Vec<CreatedRef>) {
    if let Some(layer) = doc.layer(id) {
        let tileset_id = match layer.kind {
            LayerKind::Tilemap { tileset_id } => Some(tileset_id),
            _ => None,
        };
        created.push(CreatedRef::Layer {
            id,
            name: layer.name.clone(),
            tileset_id,
        });
    }
}

/// Fails unless the layer holds cels (image or tilemap).
fn require_cels(doc: &Document, id: LayerId) -> Result<(), EngineError> {
    let layer = doc
        .layer(id)
        .ok_or_else(|| EngineError::internal(format!("resolved layer {id} is missing")))?;
    match layer.kind {
        LayerKind::Image | LayerKind::Tilemap { .. } => Ok(()),
        LayerKind::Group | LayerKind::Reference => Err(EngineError::new(
            ErrorCode::IncompatibleLayer,
            format!("Layer '{}' has no cels; use an image or tilemap layer", layer.name),
        )),
    }
}

fn resolve_target(doc: &Document, target: &Target) -> Result<(LayerId, usize), EngineError> {
    let id = resolve_layer(doc, &target.layer)?;
    let frame = resolve_frame(doc, target.frame)?;
    require_cels(doc, id)?;
    Ok((id, frame))
}

fn resolve_group(doc: &Document, r: &LayerRef) -> Result<LayerId, EngineError> {
    let id = resolve_layer(doc, r)?;
    let (is_group, name) = layer_info(doc, id)?;
    if !is_group {
        return Err(EngineError::new(
            ErrorCode::IncompatibleLayer,
            format!("Layer '{name}' is not a group, so it cannot hold other layers"),
        ));
    }
    Ok(id)
}

fn add_layer(
    doc: &mut Document,
    name: &str,
    kind: LayerKindSpec,
    parent: Option<&LayerRef>,
    index: Option<usize>,
    created: &mut Vec<CreatedRef>,
) -> Result<(), EngineError> {
    let parent_id = parent.map(|p| resolve_group(doc, p)).transpose()?;
    let id = match kind {
        LayerKindSpec::Image => doc.add_image_layer(name, parent_id)?,
        LayerKindSpec::Group => doc.add_group_layer(name, parent_id)?,
        LayerKindSpec::Tilemap { tile_width, tile_height } => {
            doc.add_tilemap_layer(name, tile_width, tile_height, parent_id)?.0
        }
    };
    place_layer(doc, id, parent_id, index)?;
    push_layer(doc, id, created);
    Ok(())
}

fn move_layer(
    doc: &mut Document,
    layer: &LayerRef,
    index: usize,
    parent: Option<&LayerRef>,
    to_root: bool,
) -> Result<(), EngineError> {
    let id = resolve_layer(doc, layer)?;
    let new_parent = match (parent, to_root) {
        (Some(_), true) => return Err(EngineError::invalid("Use either parent or to_root, not both")),
        (Some(p), false) => Some(resolve_group(doc, p)?),
        (None, true) => None,
        (None, false) => doc.layer(id).and_then(|l| l.parent_id),
    };
    // A layer cannot move into itself or anything nested inside it.
    let mut cur = new_parent;
    let mut hops = 0;
    while let Some(pid) = cur {
        if pid == id {
            return Err(EngineError::invalid("A group cannot be moved into itself or one of its own groups"));
        }
        hops += 1;
        if hops > doc.layers().len() {
            return Err(EngineError::internal("layer parent chain has a cycle"));
        }
        cur = doc.layer(pid).and_then(|l| l.parent_id);
    }
    place_layer(doc, id, new_parent, Some(index))
}

/// Puts `id` under `parent` at position `index` among that parent's other children (0 = bottom;
/// `None` or past the end = top).
fn place_layer(doc: &mut Document, id: LayerId, parent: Option<LayerId>, index: Option<usize>) -> Result<(), EngineError> {
    doc.layer_mut(id)
        .ok_or_else(|| EngineError::internal(format!("layer {id} is missing")))?
        .parent_id = parent;
    // Positions are computed in the layer list without the moved layer, which is how
    // `Document::move_layer` interprets its index.
    let others: Vec<(LayerId, Option<LayerId>)> = doc
        .layers()
        .iter()
        .filter(|l| l.id != id)
        .map(|l| (l.id, l.parent_id))
        .collect();
    let siblings: Vec<usize> = others
        .iter()
        .enumerate()
        .filter(|(_, (_, p))| *p == parent)
        .map(|(pos, _)| pos)
        .collect();
    let dest = match index {
        Some(i) if i < siblings.len() => siblings[i],
        _ => match siblings.last() {
            Some(&last) => last + 1,
            None => parent
                .and_then(|pid| others.iter().position(|(lid, _)| *lid == pid))
                .map_or(others.len(), |pos| pos + 1),
        },
    };
    Ok(doc.move_layer(id, dest)?)
}

fn merge_down(doc: &mut Document, layer: &LayerRef) -> Result<(), EngineError> {
    let id = resolve_layer(doc, layer)?;
    let layers = doc.layers();
    let idx = layers
        .iter()
        .position(|l| l.id == id)
        .ok_or_else(|| EngineError::internal(format!("layer {id} is missing")))?;
    let upper = &layers[idx];
    let below_ok = idx > 0 && layers[idx - 1].parent_id == upper.parent_id;
    if !below_ok {
        return Err(EngineError::invalid(format!(
            "Layer '{}' has no layer directly below it in the same group to merge into",
            upper.name
        )));
    }
    if upper.kind != LayerKind::Image || layers[idx - 1].kind != LayerKind::Image {
        return Err(EngineError::new(
            ErrorCode::IncompatibleLayer,
            format!(
                "merge_down needs two image layers; '{}' and '{}' are not both image layers",
                upper.name,
                layers[idx - 1].name
            ),
        ));
    }
    doc.merge_layer_down(id)?;
    Ok(())
}

fn add_frame(
    doc: &mut Document,
    after: Option<usize>,
    duration_ms: Option<u16>,
    copy: bool,
    created: &mut Vec<CreatedRef>,
) -> Result<(), EngineError> {
    let after = match after {
        Some(f) => resolve_frame(doc, f)?,
        None => doc.frame_count() - 1,
    };
    if duration_ms == Some(0) {
        return Err(EngineError::invalid("duration_ms must be at least 1"));
    }
    let index = if copy {
        let index = doc.duplicate_frame(after)?;
        if let Some(d) = duration_ms {
            doc.set_frame_duration(index, d)?;
        }
        index
    } else {
        let d = duration_ms.unwrap_or(doc.frames()[after].duration_ms);
        doc.insert_frame(after + 1, d)?
    };
    created.push(CreatedRef::Frame { index });
    Ok(())
}

fn edit_user_data(doc: &mut Document, object: &ObjectRef, edit: impl FnOnce(&mut UserData)) -> Result<(), EngineError> {
    match object {
        ObjectRef::Sprite => edit(&mut doc.user_data),
        ObjectRef::Layer { layer } => {
            let id = resolve_layer(doc, layer)?;
            let layer = doc
                .layer_mut(id)
                .ok_or_else(|| EngineError::internal(format!("layer {id} is missing")))?;
            edit(&mut layer.user_data);
        }
        ObjectRef::Cel { layer, frame } => {
            let (id, frame) = resolve_target(
                doc,
                &Target {
                    layer: layer.clone(),
                    frame: *frame,
                    frames: None,
                },
            )?;
            let cel = doc
                .layer_mut(id)
                .and_then(|l| l.cels.get_mut(frame))
                .ok_or_else(|| EngineError::internal("cel missing after target check"))?;
            edit(&mut cel.user_data);
        }
        ObjectRef::Tag { name } => {
            let id = find_tag(doc, name)?.id;
            let tag = doc
                .tag_mut(id)
                .ok_or_else(|| EngineError::internal(format!("tag {id} is missing")))?;
            edit(&mut tag.user_data);
        }
        ObjectRef::Slice { name } => {
            let matches: Vec<_> = doc.slices().iter().filter(|s| &s.name == name).collect();
            let mut slice = match matches.as_slice() {
                [s] => (*s).clone(),
                [] => {
                    let names: Vec<&str> = doc.slices().iter().map(|s| s.name.as_str()).collect();
                    return Err(EngineError::invalid(format!("No slice is named '{name}'"))
                        .with_details(serde_json::json!({ "slices": names })));
                }
                many => return Err(EngineError::invalid(format!("{} slices are named '{name}'", many.len()))),
            };
            edit(&mut slice.user_data);
            doc.update_slice(slice)?;
        }
        ObjectRef::Tileset { id } => {
            let ids: Vec<u32> = doc.tilesets().iter().map(|t| t.id).collect();
            let tileset = doc.tileset_mut(*id).ok_or_else(|| {
                EngineError::invalid(format!("No tileset has id {id}"))
                    .with_details(serde_json::json!({ "tilesets": ids }))
            })?;
            edit(&mut tileset.user_data);
        }
    }
    Ok(())
}

fn json_to_properties(map: &serde_json::Map<String, serde_json::Value>) -> Result<PropertyMap, EngineError> {
    map.iter()
        .map(|(k, v)| Ok((k.clone(), json_to_property(k, v)?)))
        .collect()
}

fn json_to_property(key: &str, value: &serde_json::Value) -> Result<PropertyValue, EngineError> {
    use serde_json::Value;
    Ok(match value {
        Value::Null => {
            return Err(EngineError::invalid(format!(
                "Property '{key}' is null; omit it instead"
            )))
        }
        Value::Bool(b) => PropertyValue::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                match i32::try_from(i) {
                    Ok(small) => PropertyValue::Int32(small),
                    Err(_) => PropertyValue::Int64(i),
                }
            } else if let Some(u) = n.as_u64() {
                PropertyValue::Uint64(u)
            } else {
                PropertyValue::Double(n.as_f64().unwrap_or_default())
            }
        }
        Value::String(s) => PropertyValue::String(s.clone()),
        Value::Array(items) => PropertyValue::Vector(
            items
                .iter()
                .map(|v| json_to_property(key, v))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Value::Object(inner) => PropertyValue::Map(json_to_properties(inner)?),
    })
}
