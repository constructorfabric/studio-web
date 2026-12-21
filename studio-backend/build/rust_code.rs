//! Reading Rust source the way the core's ratchets need it: comments,
//! string literals and test code told apart, without a parser.
//!
//! Shared by `build.rs` (the tables of which module names which) and the
//! core-to-kit ratchet's tests (`src/assembly/core_kit_tests.rs`) through
//! `#[path]`, so it uses nothing but `std`.

pub fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The first segment of every path `crate::<module>::…` names in `code`, as
/// `(module, segment)`; a `{a, b::c}` group gives each of its members.
pub fn crate_paths(code: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = code;
    while let Some(at) = rest.find("crate::") {
        let before_ok = rest[..at].chars().next_back().is_none_or(|c| !is_ident(c));
        rest = &rest[at + 7..];
        if !before_ok {
            continue;
        }
        let module: String = rest.chars().take_while(|c| is_ident(*c)).collect();
        let after = &rest[module.len()..];
        let Some(after) = after.strip_prefix("::") else {
            continue;
        };
        if let Some(group) = after.strip_prefix('{') {
            let Some(end) = group.find('}') else { continue };
            for member in group[..end].split(',') {
                let seg: String = member.trim().chars().take_while(|c| is_ident(*c)).collect();
                if !seg.is_empty() && seg != "self" {
                    out.push((module.clone(), seg));
                }
            }
        } else {
            let seg: String = after.chars().take_while(|c| is_ident(*c)).collect();
            if !seg.is_empty() {
                out.push((module.clone(), seg));
            }
        }
    }
    out
}

/// `<module>::…` paths that start a path (not `x::<module>`, not a field or
/// method), as the crate root writes `crate::<module>::…`.
pub fn bare_paths(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = code.as_bytes();
    let mut start = None;
    for (i, &b) in bytes.iter().enumerate() {
        match (ident_byte(b), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                start = None;
                let before = code[..s].trim_end();
                let inside_path = before.ends_with("::") || before.ends_with('.');
                if code[i..].starts_with("::") && !inside_path {
                    out.push(code[s..i].to_owned());
                }
            }
            _ => {}
        }
    }
    out
}

/// A file's production code and its test code. `masked` is the text with
/// comments, test items and the insides of string and char literals blanked
/// (same length, line breaks kept); `literals` are the contents of the string
/// literals outside test items. `test_masked` and `test_literals` are the same
/// of the test items alone: everything outside them blanked.
pub struct Production {
    pub masked: String,
    pub literals: Vec<String>,
    pub test_masked: String,
    pub test_literals: Vec<String>,
}

pub fn production_code(text: &str) -> Production {
    let b = text.as_bytes();
    let (mut masked, spans) = lex(b);
    let tests = test_items(&masked);
    // The test items alone: everything else blanked.
    let mut test_masked = masked.clone();
    let mut from = 0;
    for &(start, end) in &tests {
        blank(&mut test_masked, from, start);
        from = end.max(from);
    }
    let len = test_masked.len();
    blank(&mut test_masked, from, len);
    for &(from, to) in &tests {
        blank(&mut masked, from, to);
    }
    let in_tests = |s: usize| tests.iter().any(|&(from, to)| from <= s && s < to);
    let text_of = |(s, e): (usize, usize)| String::from_utf8_lossy(&b[s..e]).into_owned();
    let (test_spans, spans): (Vec<_>, Vec<_>) = spans.into_iter().partition(|&(s, _)| in_tests(s));
    Production {
        masked: String::from_utf8_lossy(&masked).into_owned(),
        literals: spans.into_iter().map(text_of).collect(),
        test_masked: String::from_utf8_lossy(&test_masked).into_owned(),
        test_literals: test_spans.into_iter().map(text_of).collect(),
    }
}

pub fn blank(m: &mut [u8], from: usize, to: usize) {
    let to = to.min(m.len());
    for c in m.iter_mut().take(to).skip(from) {
        if *c != b'\n' {
            *c = b' ';
        }
    }
}

pub fn ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Rust source with comments and the insides of literals blanked, and the
/// spans of the string literals' contents.
pub fn lex(b: &[u8]) -> (Vec<u8>, Vec<(usize, usize)>) {
    let len = b.len();
    let mut m = b.to_vec();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < len {
        let c = b[i];
        if c == b'/' && b.get(i + 1) == Some(&b'/') {
            let end = b[i..]
                .iter()
                .position(|&x| x == b'\n')
                .map_or(len, |p| i + p);
            blank(&mut m, i, end);
            i = end;
        } else if c == b'/' && b.get(i + 1) == Some(&b'*') {
            // Block comments nest.
            let mut depth = 0;
            let mut j = i;
            while j < len {
                if b[j] == b'/' && b.get(j + 1) == Some(&b'*') {
                    depth += 1;
                    j += 2;
                } else if b[j] == b'*' && b.get(j + 1) == Some(&b'/') {
                    depth -= 1;
                    j += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    j += 1;
                }
            }
            blank(&mut m, i, j);
            i = j;
        } else if c == b'"' {
            let start = i + 1;
            let mut k = start;
            while k < len && b[k] != b'"' {
                k += if b[k] == b'\\' { 2 } else { 1 };
            }
            let k = k.min(len);
            spans.push((start, k));
            blank(&mut m, start, k);
            i = k + 1;
        } else if c == b'\'' {
            if b.get(i + 1) == Some(&b'\\') {
                let mut k = (i + 3).min(len);
                while k < len && b[k] != b'\'' {
                    k += 1;
                }
                blank(&mut m, i + 1, k);
                i = k + 1;
            } else {
                let n = b.get(i + 1).map_or(1, |&x| utf8_len(x));
                if b.get(i + 1 + n) == Some(&b'\'') {
                    blank(&mut m, i + 1, i + 1 + n);
                    i += 2 + n;
                } else {
                    // A lifetime or a label.
                    i += 1;
                }
            }
        } else if ident_byte(c) {
            // A raw string (`r"…"`, `r#"…"#`, `br…`, `cr…`) starts with an
            // identifier-looking prefix; anything else is skipped whole, so
            // an `r` inside a name starts nothing.
            let mut j = i;
            while j < len && ident_byte(b[j]) {
                j += 1;
            }
            let word = &b[i..j];
            let raw = matches!(word, b"r" | b"br" | b"cr");
            if raw && matches!(b.get(j), Some(b'"' | b'#')) {
                let mut h = j;
                while b.get(h) == Some(&b'#') {
                    h += 1;
                }
                let hashes = h - j;
                if b.get(h) == Some(&b'"') {
                    let start = h + 1;
                    let mut k = start;
                    while k < len
                        && !(b[k] == b'"' && (0..hashes).all(|n| b.get(k + 1 + n) == Some(&b'#')))
                    {
                        k += 1;
                    }
                    let k = k.min(len);
                    spans.push((start, k));
                    blank(&mut m, start, k);
                    i = k + 1 + hashes;
                    continue;
                }
                // `r#ident`, a raw identifier: go on after the `#`.
                i = h;
                continue;
            }
            // `b"…"`/`c"…"` and `b'…'`: the quote is read next.
            i = j;
        } else {
            i += 1;
        }
    }
    (m, spans)
}

pub fn utf8_len(first: u8) -> usize {
    match first {
        0xF0..=0xFF => 4,
        0xE0..=0xEF => 3,
        0xC0..=0xDF => 2,
        _ => 1,
    }
}

/// The spans of the items under a test-only `#[cfg(…)]` in lexed code: the
/// attribute, any attributes after it, and the item to its end (`;`, `,`, its
/// block's closing brace, or the end of the block around it). A file with
/// `#![cfg(test)]` is test code whole.
pub fn test_items(m: &[u8]) -> Vec<(usize, usize)> {
    let len = m.len();
    let text = String::from_utf8_lossy(m);
    if text.contains("#![cfg(test)]") {
        return vec![(0, len)];
    }
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(p) = text[from..].find("#[cfg(") {
        let at = from + p;
        let attr_end = bracket_end(m, at + 1);
        from = attr_end;
        let attr = &text[at..attr_end];
        let names_test = attr.match_indices("test").any(|(i, _)| {
            attr[..i].chars().next_back().is_none_or(|c| !is_ident(c))
                && attr[i + 4..].chars().next().is_none_or(|c| !is_ident(c))
        });
        if !names_test || attr.contains("not(") || attr.contains("any(") {
            continue;
        }
        // Further attributes, then the item.
        let mut j = attr_end;
        loop {
            while j < len && m[j].is_ascii_whitespace() {
                j += 1;
            }
            if m.get(j) == Some(&b'#') && m.get(j + 1) == Some(&b'[') {
                j = bracket_end(m, j + 1);
            } else {
                break;
            }
        }
        let mut depth = 0i32;
        let mut k = j;
        let end = loop {
            if k >= len {
                break len;
            }
            match m[k] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' => {
                    depth -= 1;
                    if depth < 0 {
                        break k;
                    }
                }
                b'}' => {
                    depth -= 1;
                    if depth < 0 {
                        break k;
                    }
                    if depth == 0 {
                        break k + 1;
                    }
                }
                b';' | b',' if depth == 0 => break k + 1,
                _ => {}
            }
            k += 1;
        };
        out.push((at, end));
        from = end;
    }
    out
}

/// The index after the bracket that closes the one at `open`.
pub fn bracket_end(m: &[u8], open: usize) -> usize {
    let mut depth = 0i32;
    for (k, &c) in m.iter().enumerate().skip(open) {
        match c {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return k + 1;
                }
            }
            _ => {}
        }
    }
    m.len()
}

/// The gear names `text` declares (`#[toolkit::gear(name = "…")]`) in its
/// production code: a gear a test or a comment declares is not the file's.
pub fn declared_gear_names(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let masked = production_code(text).masked;
    let mut from = 0;
    while let Some(p) = masked[from..].find("#[toolkit::gear(") {
        let start = from + p + 16;
        from = start;
        // Read from the text: the name is a string, blanked in `masked`.
        let rest = &text[start..];
        let attr = &rest[..rest.find(")]").unwrap_or(rest.len())];
        if let Some(i) = attr.find("name = \"") {
            let value = &attr[i + 8..];
            if let Some(end) = value.find('"') {
                out.push(value[..end].to_owned());
            }
        }
    }
    out
}
