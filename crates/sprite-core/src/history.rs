use crate::{canvas::CanvasBuffer, document::Document};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;

/// Most undo steps a history keeps.
pub const MAX_HISTORY_STEPS: usize = 100;
/// Most pixel bytes a history may retain beyond what the current document already holds.
pub const MAX_HISTORY_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntryMeta {
    pub index: usize,
    pub label: String,
    pub active: bool,
}

#[derive(Debug, Clone)]
struct HistoryRecord {
    label: String,
    /// A document clone. Cel, tile, and reference pixels are shared copy-on-write with the live
    /// document and the other entries, so an entry costs only the buffers that changed.
    snapshot: Document,
}

/// Undo history of document states. Entry `cursor` is the current state, earlier entries are undo
/// targets, and later ones are redo targets. It keeps at most `max_entries` undo steps and at most
/// `max_bytes` of retained pixel data (see `retained_bytes`), dropping the oldest entries first.
#[derive(Debug, Clone)]
pub struct HistoryStack {
    max_entries: usize,
    max_bytes: u64,
    entries: Vec<HistoryRecord>,
    cursor: usize,
}

impl Default for HistoryStack {
    fn default() -> Self {
        Self::new(MAX_HISTORY_STEPS, MAX_HISTORY_BYTES)
    }
}

impl HistoryStack {
    /// `max_entries` is the number of undo steps, clamped to `1..=MAX_HISTORY_STEPS`. `max_bytes` is
    /// clamped to `MAX_HISTORY_BYTES`.
    pub fn new(max_entries: usize, max_bytes: u64) -> Self {
        Self {
            max_entries: max_entries.clamp(1, MAX_HISTORY_STEPS),
            max_bytes: max_bytes.min(MAX_HISTORY_BYTES),
            entries: Vec::new(),
            cursor: 0,
        }
    }

    pub fn reset(&mut self, label: impl Into<String>, doc: &Document) {
        self.entries.clear();
        self.entries.push(HistoryRecord {
            label: label.into(),
            snapshot: doc.clone(),
        });
        self.cursor = 0;
    }

    /// Records `doc` as the new current state, discarding any redo states.
    pub fn record(&mut self, label: impl Into<String>, doc: &Document) {
        if !self.entries.is_empty() && self.cursor + 1 < self.entries.len() {
            self.entries.truncate(self.cursor + 1);
        }
        // Skip duplicate consecutive snapshots so accidental no-op clicks don't bloat undo
        if let Some(last) = self.entries.last() {
            if last.snapshot == *doc {
                return;
            }
        }
        self.entries.push(HistoryRecord {
            label: label.into(),
            snapshot: doc.clone(),
        });
        self.cursor = self.entries.len() - 1;
        self.enforce_limits();
    }

    /// Drops the oldest entries until both the step limit and the byte budget hold. The current
    /// entry is never dropped, so a single oversized edit leaves just that entry.
    fn enforce_limits(&mut self) {
        let max_len = self.max_entries + 1;
        if self.entries.len() > max_len {
            let overflow = self.entries.len() - max_len;
            self.entries.drain(0..overflow);
            self.cursor -= overflow;
        }
        while self.cursor > 0 && self.retained_bytes() > self.max_bytes {
            self.entries.remove(0);
            self.cursor -= 1;
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.entries.is_empty() && self.cursor > 0
    }

    pub fn can_redo(&self) -> bool {
        !self.entries.is_empty() && self.cursor + 1 < self.entries.len()
    }

    /// Steps back and returns the previous state. The returned document shares pixels with the
    /// history, so returning it copies none.
    pub fn undo(&mut self) -> Option<Document> {
        if !self.can_undo() {
            return None;
        }
        self.cursor -= 1;
        self.entries.get(self.cursor).map(|r| r.snapshot.clone())
    }

    pub fn redo(&mut self) -> Option<Document> {
        if !self.can_redo() {
            return None;
        }
        self.cursor += 1;
        self.entries.get(self.cursor).map(|r| r.snapshot.clone())
    }

    pub fn jump_to(&mut self, index: usize) -> Option<Document> {
        if index >= self.entries.len() {
            return None;
        }
        self.cursor = index;
        self.entries.get(self.cursor).map(|r| r.snapshot.clone())
    }

    pub fn current_index(&self) -> usize {
        self.cursor
    }

    pub fn entries_meta(&self) -> Vec<HistoryEntryMeta> {
        self.entries
            .iter()
            .enumerate()
            .map(|(index, entry)| HistoryEntryMeta {
                index,
                label: entry.label.clone(),
                active: index == self.cursor,
            })
            .collect()
    }

    /// Pixel bytes the history keeps alive beyond the current document: each buffer held by an
    /// entry counts unless the current document or a newer entry holds the same buffer (by
    /// `Arc::ptr_eq`). Every distinct retained buffer is therefore counted once.
    pub fn retained_bytes(&self) -> u64 {
        let Some(current) = self.entries.get(self.cursor) else {
            return 0;
        };
        let mut seen: HashSet<*const CanvasBuffer> = HashSet::new();
        current.snapshot.for_each_pixel_buffer(|buf| {
            seen.insert(Arc::as_ptr(buf));
        });
        let mut total = 0u64;
        for entry in self.entries.iter().rev() {
            entry.snapshot.for_each_pixel_buffer(|buf| {
                if seen.insert(Arc::as_ptr(buf)) {
                    total += buf.raw_rgba().len() as u64;
                }
            });
        }
        total
    }
}
