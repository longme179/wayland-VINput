use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::hotkey::ToggleHotkey;

fn map_niri_token(token: &str) -> &str {
    match token {
        "mod" | "logo" | "meta" => "super",
        "control" => "ctrl",
        "return" => "enter",
        "escape" => "esc",
        "grave" => "grave",
        "minus" => "minus",
        "equal" => "equal",
        "bracketleft" => "leftbrace",
        "bracketright" => "rightbrace",
        "backslash" => "backslash",
        "semicolon" => "semicolon",
        "apostrophe" => "apostrophe",
        "comma" => "comma",
        "period" => "dot",
        "slash" => "slash",
        other => other,
    }
}

fn match_kdl_raw_string_start(bytes: &[u8], pos: usize) -> Option<(usize, usize)> {
    let n = bytes.len();
    if bytes[pos] == b'r' {
        if pos > 0 {
            let prev = bytes[pos - 1];
            if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'-' {
                return None;
            }
        }
        let mut j = pos + 1;
        while j < n && bytes[j] == b'#' {
            j += 1;
        }
        if j < n && bytes[j] == b'"' {
            return Some((j - (pos + 1), j + 1));
        }
        return None;
    }
    if bytes[pos] == b'#' {
        let mut j = pos;
        while j < n && bytes[j] == b'#' {
            j += 1;
        }
        if j < n && bytes[j] == b'"' {
            return Some((j - pos, j + 1));
        }
    }
    None
}

fn scan_kdl_lines(text: &str) -> Vec<(String, usize, usize)> {
    let mut lines = Vec::new();
    let mut buf = String::new();
    let mut opens = 0usize;
    let mut closes = 0usize;
    let bytes = text.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut in_string = false;
    let mut raw_hashes: Option<usize> = None;
    let mut block_comment_depth = 0usize;

    while i < n {
        let ch = bytes[i];
        let nxt = if i + 1 < n { bytes[i + 1] } else { 0 };

        if block_comment_depth > 0 {
            if ch == b'/' && nxt == b'*' {
                block_comment_depth += 1;
                i += 2;
                continue;
            }
            if ch == b'*' && nxt == b'/' {
                block_comment_depth -= 1;
                i += 2;
                continue;
            }
            if ch == b'\n' {
                lines.push((std::mem::take(&mut buf), opens, closes));
                opens = 0;
                closes = 0;
            }
            i += 1;
            continue;
        }

        if let Some(hashes) = raw_hashes {
            if ch == b'\n' {
                lines.push((std::mem::take(&mut buf), opens, closes));
                opens = 0;
                closes = 0;
                i += 1;
                continue;
            }
            if ch == b'"' {
                let end_pos = i + 1 + hashes;
                if end_pos <= n && bytes[i + 1..end_pos].iter().all(|&b| b == b'#') {
                    buf.push_str(&text[i..end_pos]);
                    raw_hashes = None;
                    i = end_pos;
                    continue;
                }
            }
            let Some(c) = text[i..].chars().next() else {
                break;
            };
            buf.push(c);
            i += c.len_utf8();
            continue;
        }

        if in_string {
            if ch == b'\n' {
                lines.push((std::mem::take(&mut buf), opens, closes));
                opens = 0;
                closes = 0;
                i += 1;
                continue;
            }
            if ch == b'\\' && i + 1 < n {
                let Some(next_c) = text[i + 1..].chars().next() else {
                    break;
                };
                buf.push('\\');
                buf.push(next_c);
                i += 1 + next_c.len_utf8();
                continue;
            }
            let Some(c) = text[i..].chars().next() else {
                break;
            };
            buf.push(c);
            if ch == b'"' {
                in_string = false;
            }
            i += c.len_utf8();
            continue;
        }

        if ch == b'\n' {
            lines.push((std::mem::take(&mut buf), opens, closes));
            opens = 0;
            closes = 0;
            i += 1;
            continue;
        }

        if ch == b'/' && nxt == b'/' {
            i += 2;
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        if ch == b'/' && nxt == b'*' {
            block_comment_depth = 1;
            i += 2;
            continue;
        }

        if (ch == b'r' || ch == b'#')
            && let Some((hashes, next_pos)) = match_kdl_raw_string_start(bytes, i)
        {
            raw_hashes = Some(hashes);
            buf.push_str(&text[i..next_pos]);
            i = next_pos;
            continue;
        }

        if ch == b'"' {
            in_string = true;
            buf.push('"');
            i += 1;
            continue;
        }

        if ch == b'{' {
            opens += 1;
        } else if ch == b'}' {
            closes += 1;
        }

        let Some(c) = text[i..].chars().next() else {
            break;
        };
        buf.push(c);
        i += c.len_utf8();
    }

    if !buf.is_empty() || opens > 0 || closes > 0 {
        lines.push((buf, opens, closes));
    }
    lines
}

fn extract_kdl_include_path(stripped: &str) -> Option<&str> {
    let rest = stripped.strip_prefix("include")?;
    let first = rest.chars().next()?;
    if !first.is_whitespace() {
        return None;
    }
    let after_ws = rest.trim_start();
    let after_quote = after_ws.strip_prefix('"')?;
    let end = after_quote.find('"')?;
    let path = after_quote[..end].trim();
    if path.is_empty() { None } else { Some(path) }
}

fn is_kdl_binds_header(stripped: &str) -> bool {
    let Some(rest) = stripped.strip_prefix("binds") else {
        return false;
    };
    rest.is_empty()
        || rest.starts_with(char::is_whitespace)
        || rest.starts_with('{')
}

fn extract_kdl_bind_token(stripped: &str) -> Option<&str> {
    if stripped.is_empty() || stripped.starts_with('}') {
        return None;
    }
    if let Some(after_quote) = stripped.strip_prefix('"') {
        let end = after_quote.find('"')?;
        let tok = &after_quote[..end];
        return if tok.is_empty() { None } else { Some(tok) };
    }
    let mut token = stripped.split_whitespace().next()?;
    if let Some(idx) = token.find(['{', ';']) {
        token = &token[..idx];
    }
    if token.is_empty() { None } else { Some(token) }
}

fn normalize_niri_bind(raw_bind: &str) -> Option<ToggleHotkey> {
    let mut parts = Vec::new();
    for part in raw_bind.split('+') {
        let token = part.trim();
        if token.is_empty() {
            return None;
        }
        let lower = token.to_ascii_lowercase();
        parts.push(map_niri_token(&lower).to_string());
    }
    ToggleHotkey::parse(&parts.join("+")).ok()
}

fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

fn scan_niri_kdl(path: &Path, target: &ToggleHotkey, visited: &mut HashSet<PathBuf>) -> Option<String> {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canonical) {
        return None;
    }
    let raw_text = fs::read_to_string(path).ok()?;

    let mut depth = 0usize;
    let mut binds_open_depth: Option<usize> = None;
    let mut pending_binds = false;
    let mut skip_block_depth: Option<usize> = None;

    for (line, opens, closes) in scan_kdl_lines(&raw_text) {
        let stripped = line.trim();

        if let Some(skip_depth) = skip_block_depth {
            depth = (depth + opens).saturating_sub(closes);
            if depth <= skip_depth {
                skip_block_depth = None;
            }
            continue;
        }

        if stripped.is_empty() {
            continue;
        }

        if stripped.starts_with("/-") {
            if opens > closes {
                skip_block_depth = Some(depth);
                depth = (depth + opens).saturating_sub(closes);
            }
            continue;
        }

        if pending_binds {
            if opens > closes && stripped.starts_with('{') {
                binds_open_depth = Some(depth + 1);
                pending_binds = false;
                depth = (depth + opens).saturating_sub(closes);
                continue;
            }
            pending_binds = false;
        }

        if binds_open_depth.is_none() {
            if depth == 0 {
                if let Some(inc_raw) = extract_kdl_include_path(stripped) {
                    let expanded = expand_tilde(inc_raw);
                    let inc_path = if expanded.is_absolute() {
                        expanded
                    } else {
                        path.parent().unwrap_or_else(|| Path::new(".")).join(expanded)
                    };
                    if let Some(conflict) = scan_niri_kdl(&inc_path, target, visited) {
                        return Some(conflict);
                    }
                } else if is_kdl_binds_header(stripped) {
                    if opens > closes {
                        binds_open_depth = Some(depth + 1);
                    } else if opens == 0 && closes == 0 {
                        pending_binds = true;
                    }
                }
            }
        } else if Some(depth) == binds_open_depth
            && let Some(raw_bind) = extract_kdl_bind_token(stripped)
            && let Some(parsed) = normalize_niri_bind(raw_bind)
            && &parsed == target
        {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("config.kdl");
            return Some(format!("Conflicts with Niri bind ({raw_bind}) in {name}"));
        }

        depth = (depth + opens).saturating_sub(closes);
        if let Some(open_d) = binds_open_depth
            && depth < open_d
        {
            binds_open_depth = None;
        }
    }

    None
}

pub fn find_niri_hotkey_conflict(hotkey: &ToggleHotkey, niri_config_path: Option<&Path>) -> Option<String> {
    let root = if let Some(path) = niri_config_path {
        path.to_path_buf()
    } else if let Some(xdg) = env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        PathBuf::from(xdg).join("niri/config.kdl")
    } else if let Some(home) = env::var_os("HOME") {
        PathBuf::from(home).join(".config/niri/config.kdl")
    } else {
        return None;
    };

    let mut visited = HashSet::new();
    scan_niri_kdl(&root, hotkey, &mut visited)
}
