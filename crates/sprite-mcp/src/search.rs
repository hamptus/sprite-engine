//! Plain-word search over operations, tools, and workflow recipes for `describe`.

use crate::tools::{op_signature, op_variants, tool_definitions, variant_name, OP_FAMILIES, RECIPES, TOOL_NAMES};
use serde_json::{Map, Value};
use sprite_engine::schema::OP_SYNONYMS;

/// Most results of one search.
const MAX_RESULTS: usize = 8;

/// Words that say nothing about what is wanted.
const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "at", "by", "can", "do", "for", "from", "how", "i", "in", "into", "it", "make", "me", "my", "of", "on", "or",
    "sprite", "that", "the", "this", "to", "use", "want", "with",
];

/// Weights by where a word was found.
const IN_NAME: u32 = 12;
const IN_SYNONYMS: u32 = 9;
const IN_FIELDS: u32 = 3;
const IN_TEXT: u32 = 1;

/// Lowercase words of `text`, with plural and -ing endings removed so "legs" finds "leg".
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| stem(&w.to_lowercase())).collect()
}

fn stem(word: &str) -> String {
    for (ending, least) in [("ing", 6), ("es", 6), ("s", 4)] {
        if let Some(root) = word.strip_suffix(ending) {
            if word.len() >= least && !root.ends_with('s') {
                return root.trim_end_matches('e').to_owned();
            }
        }
    }
    if word.len() > 3 { word.trim_end_matches('e').to_owned() } else { word.to_owned() }
}

/// Something `describe` can find: the line shown for it, and its words by weight.
struct Entry {
    line: String,
    words: Vec<(u32, Vec<String>)>,
}

impl Entry {
    fn score(&self, word: &str) -> u32 {
        self.words.iter().filter(|(_, list)| list.iter().any(|w| w == word)).map(|(weight, _)| *weight).max().unwrap_or(0)
    }
}

/// A tool's name and the first line of its description.
pub fn tool_line(name: &str) -> String {
    let about = tool_definitions()
        .iter()
        .find(|t| t["name"] == name)
        .and_then(|t| t["description"].as_str())
        .and_then(|d| d.lines().next())
        .unwrap_or_default();
    format!("[tool] {name}: {about}")
}

fn entries(defs: &Map<String, Value>, shared: &[(String, String)]) -> Vec<Entry> {
    let mut out = Vec::new();
    for (family, ops, hint) in OP_FAMILIES {
        for &op in *ops {
            let variant = op_variants(defs).iter().find(|v| variant_name(v) == Some(op));
            let fields = variant.and_then(|v| v["properties"].as_object()).map(|p| p.keys().cloned().collect::<Vec<_>>().join(" "));
            let about = variant.and_then(|v| v["description"].as_str()).unwrap_or_default();
            let synonyms = OP_SYNONYMS.iter().find(|(name, _)| *name == op).map(|(_, s)| s.join(" ")).unwrap_or_default();
            out.push(Entry {
                line: format!("[{family}] {}", op_signature(defs, shared, op)),
                words: vec![
                    (IN_NAME, words(op)),
                    (IN_SYNONYMS, words(&synonyms)),
                    (IN_FIELDS, words(&format!("{family} {}", fields.unwrap_or_default()))),
                    (IN_TEXT, words(&format!("{about} {hint}"))),
                ],
            });
        }
    }
    for name in TOOL_NAMES.iter().filter(|n| **n != "describe") {
        let line = tool_line(name);
        // apply_ops describes every operation, so only its name counts.
        let about = if *name == "apply_ops" { Vec::new() } else { words(&line) };
        out.push(Entry { words: vec![(IN_NAME, words(name)), (IN_TEXT, about)], line });
    }
    for (text, keywords) in RECIPES {
        out.push(Entry { line: format!("[recipe] {text}"), words: vec![(IN_SYNONYMS, words(keywords)), (IN_TEXT, words(text))] });
    }
    out
}

/// The best matches for `query`, one per line, then any words nothing matched.
pub fn search_lines(defs: &Map<String, Value>, shared: &[(String, String)], query: &str) -> Vec<String> {
    let mut wanted: Vec<(String, String)> = Vec::new();
    for word in query.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        let word = word.to_lowercase();
        let root = stem(&word);
        if !STOP_WORDS.contains(&word.as_str()) && !wanted.iter().any(|(_, r)| *r == root) {
            wanted.push((word, root));
        }
    }
    let entries = entries(defs, shared);
    let mut ranked: Vec<(u32, &Entry)> =
        entries.iter().map(|e| (wanted.iter().map(|(_, root)| e.score(root)).sum(), e)).filter(|(score, _)| *score > 0).collect();
    // A stable sort, so equal matches keep the documented order.
    ranked.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    if ranked.is_empty() {
        return vec![format!("Nothing matched \"{query}\". Call describe({{}}) to list all families and recipes.")];
    }
    let total = ranked.len();
    let mut lines: Vec<String> = ranked.iter().take(MAX_RESULTS).map(|(_, e)| e.line.clone()).collect();
    if total > MAX_RESULTS {
        lines.push(format!("Best {MAX_RESULTS} of {total} matches. Add words to narrow the search."));
    }
    let missed: Vec<&str> =
        wanted.iter().filter(|(_, root)| entries.iter().all(|e| e.score(root) == 0)).map(|(word, _)| word.as_str()).collect();
    if !missed.is_empty() {
        lines.push(format!("No match for: {}.", missed.join(", ")));
    }
    lines
}
