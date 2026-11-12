use crate::document::Document;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntryMeta {
    pub index: usize,
    pub label: String,
    pub active: bool,
}

#[derive(Debug, Clone)]
struct HistoryRecord {
    label: String,
    snapshot: Document,
}

#[derive(Debug, Clone)]
pub struct HistoryStack {
    max_entries: usize,
    entries: Vec<HistoryRecord>,
    cursor: usize,
}

impl HistoryStack {
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.clamp(4, 512),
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
        if self.entries.len() > self.max_entries {
            let overflow = self.entries.len() - self.max_entries;
            self.entries.drain(0..overflow);
        }
        self.cursor = self.entries.len() - 1;
    }

    pub fn can_undo(&self) -> bool {
        !self.entries.is_empty() && self.cursor > 0
    }

    pub fn can_redo(&self) -> bool {
        !self.entries.is_empty() && self.cursor + 1 < self.entries.len()
    }

    pub fn undo(&mut self) -> Option<&Document> {
        if !self.can_undo() {
            return None;
        }
        self.cursor -= 1;
        self.entries.get(self.cursor).map(|r| &r.snapshot)
    }

    pub fn redo(&mut self) -> Option<&Document> {
        if !self.can_redo() {
            return None;
        }
        self.cursor += 1;
        self.entries.get(self.cursor).map(|r| &r.snapshot)
    }

    pub fn jump_to(&mut self, index: usize) -> Option<&Document> {
        if index >= self.entries.len() {
            return None;
        }
        self.cursor = index;
        self.entries.get(self.cursor).map(|r| &r.snapshot)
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
}
