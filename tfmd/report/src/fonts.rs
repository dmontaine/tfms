// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Fonts for the PDF writer: found on the machine, never vendored or downloaded.
//!
//! A font family is looked up in the directories fontconfig names (`<dir>` elements of `/etc/fonts/fonts.conf` and
//! `/etc/fonts/conf.d/*.conf`, read as text - no fontconfig library, no exec of `fc-match`), the standard font
//! directories, and any directory the caller adds (those first).  A file is a candidate when its name says family
//! and style (`NotoSans-Bold.ttf`), and is accepted when the font's own `name` table agrees.  Only TrueType and
//! OpenType files (`.ttf`, `.otf`) are read; a collection (`.ttc`) is not.
//!
//! A [`Library`] loads the faces a report needs.  For each of the four styles (regular, bold, italic, bold italic) it
//! builds a CHAIN: the report's family first, then fallbacks that are loaded only when a character of the document is
//! missing from the faces before them (Noto Sans, DejaVu Sans, Noto Sans Arabic, Noto Sans Hebrew, and symbol faces).

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// The family a report uses unless it says another.
pub const DEFAULT_FAMILY: &str = "Noto Sans";

/// Families tried after the report's own, in this order, when a character is missing.
pub const FALLBACKS: &[&str] = &["Noto Sans", "DejaVu Sans", "Noto Sans Arabic", "Noto Sans Hebrew", "Noto Sans Symbols", "Noto Sans Symbols 2", "Noto Sans Math"];

/// Style numbers: regular, bold, italic, bold italic.
pub fn style_of(bold: bool, italic: bool) -> usize {
    usize::from(bold) + 2 * usize::from(italic)
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

fn strip_comments(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find("<!--") {
        out.push_str(&rest[..i]);
        match rest[i..].find("-->") {
            Some(j) => rest = &rest[i + j + 3..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

/// The `<dir>` entries of one fontconfig file.
fn conf_dirs(text: &str, out: &mut Vec<PathBuf>) {
    let t = strip_comments(text);
    let mut rest = t.as_str();
    while let Some(i) = rest.find("<dir") {
        let after = &rest[i + 4..];
        // `<dirname>` and the like are not `<dir>`
        if !after.starts_with(|c: char| c == '>' || c.is_whitespace()) {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else { break };
        let attrs = &after[..gt];
        let Some(end) = after[gt..].find("</dir>") else { break };
        let body = after[gt + 1..gt + end].trim();
        rest = &after[gt + end..];
        if body.is_empty() {
            continue;
        }
        let p = if attrs.contains("prefix=\"xdg\"") {
            let base = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).or_else(|| home().map(|h| h.join(".local/share")));
            match base {
                Some(b) => b.join(body),
                None => continue,
            }
        } else if let Some(r) = body.strip_prefix("~/") {
            match home() {
                Some(h) => h.join(r),
                None => continue,
            }
        } else {
            PathBuf::from(body)
        };
        out.push(p);
    }
}

/// The directories fonts are looked for in: those fontconfig's files name, then the usual places.
pub fn system_dirs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    let mut confs: Vec<PathBuf> = vec![PathBuf::from("/etc/fonts/fonts.conf")];
    if let Ok(rd) = std::fs::read_dir("/etc/fonts/conf.d") {
        let mut names: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "conf")).collect();
        names.sort();
        confs.extend(names);
    }
    for c in confs {
        if let Ok(t) = std::fs::read_to_string(&c) {
            conf_dirs(&t, &mut v);
        }
    }
    for d in ["/usr/share/fonts", "/usr/local/share/fonts"] {
        v.push(PathBuf::from(d));
    }
    if let Some(h) = home() {
        v.push(h.join(".fonts"));
        v.push(h.join(".local/share/fonts"));
    }
    let mut seen = BTreeSet::new();
    v.retain(|p| p.is_dir() && seen.insert(p.clone()));
    v
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 6 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut items: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    items.sort();
    for p in items {
        if p.is_dir() {
            walk(&p, depth + 1, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ttf") || x.eq_ignore_ascii_case("otf")) {
            out.push(p);
        }
    }
}

const STYLE_WORDS: &[&str] = &["regular", "book", "roman", "bold", "italic", "oblique"];

/// What the style words of a file name say: `None` when the rest of the name is not style words (another family).
fn name_style(rest: &str) -> Option<(bool, bool)> {
    let mut r = rest;
    let (mut bold, mut italic) = (false, false);
    'outer: while !r.is_empty() {
        for w in STYLE_WORDS {
            if let Some(x) = r.strip_prefix(w) {
                match *w {
                    "bold" => bold = true,
                    "italic" | "oblique" => italic = true,
                    _ => {}
                }
                r = x;
                continue 'outer;
            }
        }
        return None;
    }
    Some((bold, italic))
}

/// The family of a font file as its `name` table says (typographic family first).
fn family_of(face: &ttf_parser::Face) -> Option<String> {
    for id in [ttf_parser::name_id::TYPOGRAPHIC_FAMILY, ttf_parser::name_id::FAMILY] {
        for n in face.names() {
            if n.name_id == id {
                if let Some(s) = n.to_string() {
                    return Some(s);
                }
            }
        }
    }
    None
}

/// Finds the font file of `family` in the style asked for, in `dirs`.
pub fn find_face(family: &str, bold: bool, italic: bool, dirs: &[PathBuf]) -> Option<(PathBuf, Vec<u8>)> {
    let want = norm(family);
    if want.is_empty() {
        return None;
    }
    let mut files = Vec::new();
    for d in dirs {
        walk(d, 0, &mut files);
    }
    for p in files {
        let stem = norm(p.file_stem().and_then(|s| s.to_str()).unwrap_or(""));
        let Some(rest) = stem.strip_prefix(&want) else { continue };
        if name_style(rest) != Some((bold, italic)) {
            continue;
        }
        let Ok(data) = std::fs::read(&p) else { continue };
        let Ok(face) = ttf_parser::Face::parse(&data, 0) else { continue };
        if family_of(&face).is_some_and(|f| norm(&f) == want) && face.is_bold() == bold && face.is_italic() == italic {
            return Some((p, data));
        }
    }
    None
}

pub struct LoadedFont {
    pub path: PathBuf,
    pub data: Vec<u8>,
}

/// The faces of one run of the PDF writer.
pub struct Library {
    dirs: Vec<PathBuf>,
    pub files: Vec<LoadedFont>,
    cache: HashMap<(String, usize), Option<usize>>,
    pub notes: Vec<String>,
}

impl Library {
    /// `extra` directories are searched before the system's.
    pub fn new(extra: &[PathBuf]) -> Library {
        let mut dirs: Vec<PathBuf> = extra.iter().filter(|p| p.is_dir()).cloned().collect();
        dirs.extend(system_dirs());
        Library { dirs, files: Vec::new(), cache: HashMap::new(), notes: Vec::new() }
    }

    fn load(&mut self, family: &str, style: usize) -> Option<usize> {
        let key = (norm(family), style);
        if let Some(r) = self.cache.get(&key) {
            return *r;
        }
        let found = find_face(family, style & 1 == 1, style & 2 == 2, &self.dirs);
        let r = found.map(|(path, data)| match self.files.iter().position(|f| f.path == path) {
            Some(i) => i,
            None => {
                self.files.push(LoadedFont { path, data });
                self.files.len() - 1
            }
        });
        self.cache.insert(key, r);
        r
    }

    /// The face of `family` for `style`; the regular face of the family stands in for a style it lacks.
    fn load_styled(&mut self, family: &str, style: usize, primary: bool) -> Option<usize> {
        if let Some(i) = self.load(family, style) {
            return Some(i);
        }
        if style != 0 {
            if let Some(i) = self.load(family, 0) {
                if primary {
                    let what = ["regular", "bold", "italic", "bold italic"][style];
                    let note = format!("the font {} has no {} face on this machine: its regular face is used", family, what);
                    if !self.notes.contains(&note) {
                        self.notes.push(note);
                    }
                }
                return Some(i);
            }
        }
        None
    }

    fn covers(&self, i: usize, c: char) -> bool {
        ttf_parser::Face::parse(&self.files[i].data, 0).ok().and_then(|f| f.glyph_index(c)).is_some()
    }

    /// The chain of faces for `style`: the report's family, then the fallbacks that cover something the earlier ones do not.
    /// Errors when neither the family nor any of the fallbacks can be found.
    pub fn chain(&mut self, family: &str, style: usize, chars: &BTreeSet<char>) -> Result<Vec<usize>, String> {
        let mut chain: Vec<usize> = Vec::new();
        let mut first = self.load_styled(family, style, true);
        if first.is_none() {
            let note = format!("the font family {} was not found: another family stands in", family);
            if !self.notes.contains(&note) {
                self.notes.push(note);
            }
            for f in FALLBACKS {
                first = self.load_styled(f, style, false);
                if first.is_some() {
                    break;
                }
            }
        }
        let Some(first) = first else {
            let looked: Vec<String> = self.dirs.iter().map(|d| d.display().to_string()).collect();
            return Err(format!("no font file for the family {} (and none of Noto Sans, DejaVu Sans) was found in {}: install a font package (fonts-noto-core) or name a directory with --font-dir", family, looked.join(", ")));
        };
        chain.push(first);
        let mut missing: Vec<char> = chars.iter().copied().filter(|c| !c.is_control() && !chain.iter().any(|i| self.covers(*i, *c))).collect();
        for f in FALLBACKS {
            if missing.is_empty() {
                break;
            }
            let Some(i) = self.load_styled(f, style, false) else { continue };
            if chain.contains(&i) {
                continue;
            }
            let before = missing.len();
            missing.retain(|c| !self.covers(i, *c));
            if missing.len() < before {
                chain.push(i);
            }
        }
        Ok(chain)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conf_dirs_reads_the_dir_elements() {
        let mut v = Vec::new();
        conf_dirs("<fontconfig><!-- <dir>/no</dir> --><dir>/usr/share/fonts</dir><dirname>x</dirname><dir prefix=\"xdg\">fonts</dir><dir>~/f</dir></fontconfig>", &mut v);
        assert!(v.contains(&PathBuf::from("/usr/share/fonts")));
        assert!(!v.contains(&PathBuf::from("/no")));
        assert!(!v.iter().any(|p| p.ends_with("x")));
    }

    #[test]
    fn style_words_are_read_from_a_file_name() {
        assert_eq!(name_style(""), Some((false, false)));
        assert_eq!(name_style("regular"), Some((false, false)));
        assert_eq!(name_style("bolditalic"), Some((true, true)));
        assert_eq!(name_style("arabicregular"), None);
        assert_eq!(name_style("mono"), None);
    }
}
