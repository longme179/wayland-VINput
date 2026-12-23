use std::collections::HashMap;
use std::sync::OnceLock;

use super::segmenter::canonical_syllable;

const DICT_DATA: &str = include_str!("../../../data/zh_pinyin.txt");
const MAX_ABBR_ENTRIES: usize = 36;
const JOINED_COLLISION_HEAD: usize = 3;

static DICT: OnceLock<PinyinDict> = OnceLock::new();

#[derive(Debug)]
pub struct DictEntry {
    pub key: &'static str,
    pub candidates: Vec<&'static str>,
    pub weight: u32,
    pub syllable_count: u8,
}

pub struct PinyinDict {
    entries: Vec<DictEntry>,
    joined_index: HashMap<String, Vec<usize>>,
    abbr_index: HashMap<String, Vec<usize>>,
}

pub fn get() -> &'static PinyinDict {
    DICT.get_or_init(|| PinyinDict::parse(DICT_DATA))
}

pub fn is_loaded() -> bool {
    DICT.get().is_some()
}

impl PinyinDict {
    pub fn parse(raw: &'static str) -> Self {
        let mut entries = Vec::with_capacity(9200);
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let mut cols = trimmed.split('\t');
            let Some(key) = cols.next() else {
                continue;
            };
            let Some(cands_col) = cols.next() else {
                continue;
            };
            let weight = cols
                .next()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            let candidates: Vec<&'static str> =
                cands_col.split(',').filter(|c| !c.is_empty()).collect();
            if key.is_empty() || candidates.is_empty() {
                continue;
            }
            let syllable_count = (key.bytes().filter(|&b| b == b'\'').count() + 1)
                .min(usize::from(u8::MAX)) as u8;
            entries.push(DictEntry {
                key,
                candidates,
                weight,
                syllable_count,
            });
        }

        if !entries.is_sorted_by(|a, b| a.key <= b.key) {
            entries.sort_by(|a, b| a.key.cmp(b.key));
        }

        let mut joined_index: HashMap<String, Vec<usize>> = HashMap::with_capacity(entries.len());
        let mut abbr_index: HashMap<String, Vec<usize>> = HashMap::with_capacity(2048);

        for (idx, entry) in entries.iter().enumerate() {
            let joined = entry.key.replace('\'', "");
            joined_index.entry(joined).or_default().push(idx);

            if (2..=4).contains(&entry.syllable_count) {
                let abbr: String = entry
                    .key
                    .split('\'')
                    .filter_map(|syl| syl.chars().next())
                    .collect();
                if abbr.len() == usize::from(entry.syllable_count) {
                    abbr_index.entry(abbr).or_default().push(idx);
                }
            }
        }

        for indices in joined_index.values_mut() {
            indices.sort_by(|&a, &b| {
                entries[b]
                    .weight
                    .cmp(&entries[a].weight)
                    .then_with(|| entries[a].key.cmp(entries[b].key))
            });
        }

        for indices in abbr_index.values_mut() {
            indices.sort_by(|&a, &b| {
                entries[b]
                    .weight
                    .cmp(&entries[a].weight)
                    .then_with(|| entries[a].key.cmp(entries[b].key))
            });
            indices.truncate(MAX_ABBR_ENTRIES);
        }

        Self {
            entries,
            joined_index,
            abbr_index,
        }
    }

    pub fn lookup_exact_key(&self, key: &str) -> Option<&DictEntry> {
        self.entries
            .binary_search_by(|entry| entry.key.cmp(key))
            .ok()
            .map(|idx| &self.entries[idx])
    }

    pub fn lookup_syllables_key(&self, syllables: &[&str]) -> Option<&DictEntry> {
        if syllables.is_empty() {
            return None;
        }
        if syllables.len() == 1 {
            return self.lookup_exact_key(canonical_syllable(syllables[0]));
        }
        let mut key = String::with_capacity(syllables.len() * 5);
        for (idx, syl) in syllables.iter().enumerate() {
            if idx > 0 {
                key.push('\'');
            }
            key.push_str(canonical_syllable(syl));
        }
        self.lookup_exact_key(&key)
    }

    pub fn lookup_exact_joined(&self, joined: &str) -> Vec<&'static str> {
        let Some(indices) = self.joined_index.get(joined) else {
            return Vec::new();
        };
        if indices.len() == 1 {
            return self.entries[indices[0]].candidates.clone();
        }
        let mut out = Vec::new();
        for &idx in indices {
            out.extend(self.entries[idx].candidates.iter().take(JOINED_COLLISION_HEAD).copied());
        }
        for &idx in indices {
            out.extend(self.entries[idx].candidates.iter().skip(JOINED_COLLISION_HEAD).copied());
        }
        out
    }

    pub fn lookup_single_prefix(&self, prefix: &str, limit: usize) -> Vec<&'static str> {
        if prefix.is_empty() || limit == 0 {
            return Vec::new();
        }
        let start = self.entries.partition_point(|entry| entry.key < prefix);
        let mut matched: Vec<&DictEntry> = Vec::new();
        for entry in &self.entries[start..] {
            if !entry.key.starts_with(prefix) {
                break;
            }
            if entry.syllable_count == 1 {
                matched.push(entry);
            }
        }
        matched.sort_by(|a, b| b.weight.cmp(&a.weight).then_with(|| a.key.cmp(b.key)));

        let mut out = Vec::with_capacity(limit.min(matched.len() * 4));
        for entry in &matched {
            if out.len() >= limit {
                return out;
            }
            if let Some(&first) = entry.candidates.first() {
                out.push(first);
            }
        }
        for entry in &matched {
            for &cand in entry.candidates.iter().skip(1).take(3) {
                if out.len() >= limit {
                    return out;
                }
                out.push(cand);
            }
        }
        for entry in &matched {
            for &cand in entry.candidates.iter().skip(4) {
                if out.len() >= limit {
                    return out;
                }
                out.push(cand);
            }
        }
        out
    }

    pub fn lookup_phrase_prefix(
        &self,
        prefix: &str,
        syllable_count: usize,
        limit: usize,
    ) -> Vec<&'static str> {
        if prefix.is_empty() || limit == 0 {
            return Vec::new();
        }
        let start = self.entries.partition_point(|entry| entry.key < prefix);
        let mut matched: Vec<&DictEntry> = Vec::new();
        for entry in &self.entries[start..] {
            if !entry.key.starts_with(prefix) {
                break;
            }
            if usize::from(entry.syllable_count) == syllable_count {
                matched.push(entry);
            }
        }
        matched.sort_by(|a, b| b.weight.cmp(&a.weight).then_with(|| a.key.cmp(b.key)));

        let mut out = Vec::with_capacity(limit.min(matched.len() * 2));
        for entry in matched {
            for &cand in &entry.candidates {
                if out.len() >= limit {
                    return out;
                }
                out.push(cand);
            }
        }
        out
    }

    pub fn lookup_abbreviation(&self, abbr: &str, limit: usize) -> Vec<&'static str> {
        let Some(indices) = self.abbr_index.get(abbr) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(limit.min(indices.len() * 2));
        for &idx in indices {
            if out.len() >= limit {
                return out;
            }
            if let Some(&first) = self.entries[idx].candidates.first() {
                out.push(first);
            }
        }
        for &idx in indices {
            for &cand in self.entries[idx].candidates.iter().skip(1) {
                if out.len() >= limit {
                    return out;
                }
                out.push(cand);
            }
        }
        out
    }

    pub fn compose_greedy_phrases(&self, canonical_tokens: &[&str]) -> Vec<String> {
        let mut results = Vec::with_capacity(2);
        if let Some(greedy) = self.compose_with_max_span(canonical_tokens, 4) {
            results.push(greedy);
        }
        if let Some(single_char) = self.compose_with_max_span(canonical_tokens, 1)
            && !results.iter().any(|existing| existing == &single_char)
        {
            results.push(single_char);
        }
        results
    }

    fn compose_with_max_span(
        &self,
        canonical_tokens: &[&str],
        span_cap: usize,
    ) -> Option<String> {
        let mut composed = String::new();
        let mut idx = 0;
        while idx < canonical_tokens.len() {
            let max_span = (canonical_tokens.len() - idx).min(span_cap);
            let mut matched = false;
            for span in (1..=max_span).rev() {
                if let Some(entry) = self.lookup_syllables_key(&canonical_tokens[idx..idx + span])
                    && let Some(&top) = entry.candidates.first()
                {
                    composed.push_str(top);
                    idx += span;
                    matched = true;
                    break;
                }
            }
            if !matched {
                return None;
            }
        }
        (!composed.is_empty()).then_some(composed)
    }
}
