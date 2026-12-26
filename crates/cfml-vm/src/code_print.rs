//! The source excerpt in a `tagContext` entry: Lucee's `codePrintPlain` and
//! `codePrintHTML`.
//!
//! Lucee gives each frame the failing line and two lines either side, as
//! `N: text`. The plain form is the text as written; the HTML form escapes it
//! (`&`, `<`, `>`, `"` and the HTML 4 named entities, a space as `&nbsp;`, a tab
//! as three), puts `<br>` after each line and `<b>` around the failing one. Read
//! off a Lucee 7.1.2.191 for every code point from U+0080 to U+2FFF.
//!
//! Nothing here runs when an error is thrown: a frame's excerpt is built when its
//! `tagContext` is built, that is when the error is caught. The file is read
//! through the VM's [`Vfs`] (so an embedded application and the sandbox see the
//! same files the engine compiled) and its lines are kept per file, checked
//! against the file's modification time, so catching the same error again does
//! not read the file again.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use cfml_common::vfs::Vfs;

/// Lines of context either side of the failing line.
const CONTEXT: usize = 2;
/// Files kept; the whole cache is dropped when it grows past this.
const MAX_FILES: usize = 256;
/// A file larger than this is read for the excerpt but not kept.
const MAX_CACHED_BYTES: usize = 1 << 20;
/// Rendered excerpts kept per file.
const MAX_RENDERED: usize = 64;
/// How long a file is trusted before its modification time is looked at again
/// (and an unreadable one is tried again). A stack of thirty frames caught in a
/// loop must not cost thirty `stat` calls each time.
const RECHECK: Duration = Duration::from_secs(1);

struct Cached {
    modified: Option<SystemTime>,
    checked: Instant,
    /// `None`: the file could not be read.
    lines: Option<Arc<Vec<String>>>,
    rendered: HashMap<usize, Option<(String, String)>>,
}

impl Cached {
    fn render(&mut self, line: usize) -> Option<(String, String)> {
        let lines = self.lines.as_ref()?;
        if self.rendered.len() >= MAX_RENDERED {
            self.rendered.clear();
        }
        self.rendered.entry(line).or_insert_with(|| excerpt(lines, line)).clone()
    }
}

/// The files read through one VFS. The entry holds the VFS itself, so its address
/// (the cache key) cannot be handed to a different one while the entry exists.
struct PerVfs {
    _pin: Arc<dyn Vfs>,
    files: HashMap<String, Cached>,
}

/// VFS instances kept; the whole cache is dropped when it grows past this.
const MAX_VFS: usize = 16;

static CACHE: Mutex<Option<HashMap<usize, PerVfs>>> = Mutex::new(None);

/// Run `f` on the cached files of `vfs`.
fn with_files<R>(vfs: &Arc<dyn Vfs>, f: impl FnOnce(&mut HashMap<String, Cached>) -> R) -> R {
    let mut guard = CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    let id = Arc::as_ptr(vfs) as *const () as usize;
    if map.len() >= MAX_VFS && !map.contains_key(&id) {
        map.clear();
    }
    let entry = map.entry(id).or_insert_with(|| PerVfs { _pin: vfs.clone(), files: HashMap::new() });
    f(&mut entry.files)
}

/// `(codePrintPlain, codePrintHTML)` for `line` (1-based) of `path`; `None` when
/// the template cannot be read or has no such line.
pub(crate) fn code_print(vfs: &Arc<dyn Vfs>, path: &str, line: usize) -> Option<(String, String)> {
    if path.is_empty() || line == 0 {
        return None;
    }
    let now = Instant::now();
    // A file looked at within the last second is trusted as it is.
    let stale = with_files(vfs, |files| match files.get_mut(path) {
        Some(c) if now.duration_since(c.checked) < RECHECK => Err(c.render(line)),
        Some(_) => Ok(true),
        None => Ok(false),
    });
    let stale = match stale {
        Err(done) => return done,
        Ok(stale) => stale,
    };
    let modified = vfs.modified(path).ok();
    if stale {
        let hit = with_files(vfs, |files| {
            let c = files.get_mut(path)?;
            if modified.is_some() && c.modified == modified && c.lines.is_some() {
                c.checked = now;
                return Some(c.render(line));
            }
            None
        });
        if let Some(done) = hit {
            return done;
        }
    }
    let text = vfs.read_to_string(path).ok();
    let lines = text.as_ref().map(|t| Arc::new(t.lines().map(str::to_string).collect::<Vec<_>>()));
    let mut entry = Cached { modified, checked: now, lines, rendered: HashMap::new() };
    let result = entry.render(line);
    if text.as_ref().map_or(true, |t| t.len() <= MAX_CACHED_BYTES) {
        with_files(vfs, |files| {
            if files.len() >= MAX_FILES {
                files.clear();
            }
            files.insert(path.to_string(), entry);
        });
    }
    result
}

fn excerpt(lines: &[String], line: usize) -> Option<(String, String)> {
    if line > lines.len() {
        return None;
    }
    let from = line.saturating_sub(CONTEXT).max(1);
    let to = (line + CONTEXT).min(lines.len());
    let mut plain = String::new();
    let mut html = String::new();
    for n in from..=to {
        let text = &lines[n - 1];
        plain.push_str(&format!("{n}: {text}\n"));
        if n == line {
            html.push_str(&format!("<b>{n}: {}</b><br>\n", escape_html(text)));
        } else {
            html.push_str(&format!("{n}: {}<br>\n", escape_html(text)));
        }
    }
    Some((plain, html))
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + text.len() / 4);
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            ' ' => out.push_str("&nbsp;"),
            '\t' => out.push_str("&nbsp;&nbsp;&nbsp;"),
            c if (c as u32) < 0x80 => out.push(c),
            c => match ENTITIES.binary_search_by_key(&(c as u32), |(cp, _)| *cp) {
                Ok(i) => {
                    out.push('&');
                    out.push_str(ENTITIES[i].1);
                    out.push(';');
                }
                Err(_) => out.push(c),
            },
        }
    }
    out
}

/// The HTML 4 named entities Lucee emits above ASCII, by code point.
const ENTITIES: &[(u32, &str)] = &[
    (0xa0, "nbsp"), (0xa1, "iexcl"), (0xa2, "cent"), (0xa3, "pound"), (0xa4, "curren"),
    (0xa5, "yen"), (0xa6, "brvbar"), (0xa7, "sect"), (0xa8, "uml"), (0xa9, "copy"),
    (0xaa, "ordf"), (0xab, "laquo"), (0xac, "not"), (0xad, "shy"), (0xae, "reg"),
    (0xaf, "macr"), (0xb0, "deg"), (0xb1, "plusmn"), (0xb2, "sup2"), (0xb3, "sup3"),
    (0xb4, "acute"), (0xb5, "micro"), (0xb6, "para"), (0xb7, "middot"), (0xb8, "cedil"),
    (0xb9, "sup1"), (0xba, "ordm"), (0xbb, "raquo"), (0xbc, "frac14"), (0xbd, "frac12"),
    (0xbe, "frac34"), (0xbf, "iquest"), (0xc0, "Agrave"), (0xc1, "Aacute"), (0xc2, "Acirc"),
    (0xc3, "Atilde"), (0xc4, "Auml"), (0xc5, "Aring"), (0xc6, "AElig"), (0xc7, "Ccedil"),
    (0xc8, "Egrave"), (0xc9, "Eacute"), (0xca, "Ecirc"), (0xcb, "Euml"), (0xcc, "Igrave"),
    (0xcd, "Iacute"), (0xce, "Icirc"), (0xcf, "Iuml"), (0xd0, "ETH"), (0xd1, "Ntilde"),
    (0xd2, "Ograve"), (0xd3, "Oacute"), (0xd4, "Ocirc"), (0xd5, "Otilde"), (0xd6, "Ouml"),
    (0xd7, "times"), (0xd8, "Oslash"), (0xd9, "Ugrave"), (0xda, "Uacute"), (0xdb, "Ucirc"),
    (0xdc, "Uuml"), (0xdd, "Yacute"), (0xde, "THORN"), (0xdf, "szlig"), (0xe0, "agrave"),
    (0xe1, "aacute"), (0xe2, "acirc"), (0xe3, "atilde"), (0xe4, "auml"), (0xe5, "aring"),
    (0xe6, "aelig"), (0xe7, "ccedil"), (0xe8, "egrave"), (0xe9, "eacute"), (0xea, "ecirc"),
    (0xeb, "euml"), (0xec, "igrave"), (0xed, "iacute"), (0xee, "icirc"), (0xef, "iuml"),
    (0xf0, "eth"), (0xf1, "ntilde"), (0xf2, "ograve"), (0xf3, "oacute"), (0xf4, "ocirc"),
    (0xf5, "otilde"), (0xf6, "ouml"), (0xf7, "divide"), (0xf8, "oslash"), (0xf9, "ugrave"),
    (0xfa, "uacute"), (0xfb, "ucirc"), (0xfc, "uuml"), (0xfd, "yacute"), (0xfe, "thorn"),
    (0xff, "yuml"), (0x192, "fnof"), (0x2c6, "circ"), (0x2dc, "tilde"), (0x391, "OElig"),
    (0x392, "oelig"), (0x393, "Gamma"), (0x394, "Delta"), (0x395, "Epsilon"), (0x396, "Zeta"),
    (0x397, "Eta"), (0x398, "Theta"), (0x399, "Iota"), (0x39a, "Kappa"), (0x39b, "Lambda"),
    (0x39c, "Mu"), (0x39d, "Nu"), (0x39e, "Xi"), (0x39f, "Scaron"), (0x3a0, "scaron"),
    (0x3a1, "Rho"), (0x3a3, "Sigma"), (0x3a4, "Tau"), (0x3a5, "Upsilon"), (0x3a6, "Phi"),
    (0x3a7, "Chi"), (0x3a8, "Psi"), (0x3a9, "Omega"), (0x3b1, "alpha"), (0x3b2, "beta"),
    (0x3b3, "gamma"), (0x3b4, "delta"), (0x3b5, "epsilon"), (0x3b6, "zeta"), (0x3b7, "Yuml"),
    (0x3b8, "theta"), (0x3b9, "iota"), (0x3ba, "kappa"), (0x3bb, "lambda"), (0x3bc, "mu"),
    (0x3bd, "nu"), (0x3be, "xi"), (0x3bf, "omicron"), (0x3c0, "pi"), (0x3c1, "rho"),
    (0x3c2, "sigmaf"), (0x3c3, "sigma"), (0x3c4, "tau"), (0x3c5, "upsilon"), (0x3c6, "phi"),
    (0x3c7, "chi"), (0x3c8, "psi"), (0x3c9, "omega"), (0x3d1, "thetasym"), (0x3d2, "upsih"),
    (0x3d6, "piv"), (0x2002, "ensp"), (0x2003, "emsp"), (0x2009, "thinsp"), (0x200c, "zwnj"),
    (0x200d, "zwj"), (0x200e, "lrm"), (0x200f, "rlm"), (0x2013, "ndash"), (0x2014, "mdash"),
    (0x2018, "lsquo"), (0x2019, "rsquo"), (0x201a, "sbquo"), (0x201c, "ldquo"),
    (0x201d, "rdquo"), (0x201e, "bdquo"), (0x2020, "dagger"), (0x2021, "Dagger"),
    (0x2022, "bull"), (0x2026, "hellip"), (0x2030, "permil"), (0x2032, "prime"),
    (0x2033, "Prime"), (0x2039, "lsaquo"), (0x203a, "rsaquo"), (0x203e, "oline"),
    (0x2044, "frasl"), (0x20ac, "euro"), (0x2111, "image"), (0x2118, "weierp"),
    (0x211c, "real"), (0x2122, "trade"), (0x2135, "alefsym"), (0x2190, "larr"),
    (0x2191, "uarr"), (0x2192, "rarr"), (0x2193, "darr"), (0x2194, "harr"), (0x21b5, "crarr"),
    (0x21d0, "lArr"), (0x21d1, "uArr"), (0x21d2, "rArr"), (0x21d3, "dArr"), (0x21d4, "hArr"),
    (0x2200, "forall"), (0x2202, "part"), (0x2203, "exist"), (0x2205, "empty"),
    (0x2207, "nabla"), (0x2208, "isin"), (0x2209, "notin"), (0x220b, "ni"), (0x220f, "prod"),
    (0x2211, "sum"), (0x2212, "minus"), (0x2217, "lowast"), (0x221a, "radic"), (0x221d, "prop"),
    (0x221e, "infin"), (0x2220, "ang"), (0x2227, "and"), (0x2228, "or"), (0x2229, "cap"),
    (0x222a, "cup"), (0x222b, "int"), (0x2234, "there4"), (0x223c, "sim"), (0x2245, "cong"),
    (0x2248, "asymp"), (0x2260, "ne"), (0x2261, "equiv"), (0x2264, "le"), (0x2265, "ge"),
    (0x2282, "sub"), (0x2283, "sup"), (0x2286, "sube"), (0x2287, "supe"), (0x2295, "oplus"),
    (0x2297, "otimes"), (0x22a5, "perp"), (0x22c5, "sdot"), (0x2308, "lceil"),
    (0x2309, "rceil"), (0x230a, "lfloor"), (0x230b, "rfloor"), (0x2329, "lang"),
    (0x232a, "rang"), (0x25ca, "loz"), (0x2660, "spades"), (0x2663, "clubs"),
    (0x2665, "hearts"), (0x2666, "diams"),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<String> {
        s.lines().map(str::to_string).collect()
    }

    #[test]
    fn the_window_is_two_lines_either_side_clamped_to_the_file() {
        let l = lines("a\nb\nc\nd\ne\nf\ng");
        assert_eq!(excerpt(&l, 4).unwrap().0, "2: b\n3: c\n4: d\n5: e\n6: f\n");
        assert_eq!(excerpt(&l, 1).unwrap().0, "1: a\n2: b\n3: c\n");
        assert_eq!(excerpt(&l, 7).unwrap().0, "5: e\n6: f\n7: g\n");
        assert!(excerpt(&l, 8).is_none());
    }

    #[test]
    fn html_bolds_the_failing_line_and_escapes_like_lucee() {
        let l = lines("x = \"a\";\n\t<b>&amp; \u{e9}\u{20ac}\u{65e5}'s");
        let (_, html) = excerpt(&l, 2).unwrap();
        assert_eq!(
            html,
            "1: x&nbsp;=&nbsp;&quot;a&quot;;<br>\n<b>2: &nbsp;&nbsp;&nbsp;&lt;b&gt;&amp;amp;&nbsp;&eacute;&euro;\u{65e5}'s</b><br>\n"
        );
    }

    #[test]
    fn a_file_is_reread_once_its_modification_time_is_rechecked_and_a_missing_one_has_no_excerpt() {
        use cfml_common::vfs::RealFs;
        let dir = std::env::temp_dir().join(format!("rcfml-code-print-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("t.cfm");
        let path = file.to_string_lossy().to_string();
        std::fs::write(&file, "one\ntwo\nthree\n").unwrap();
        let vfs: Arc<dyn Vfs> = Arc::new(RealFs);
        let (plain, _) = code_print(&vfs, &path, 2).expect("readable");
        assert_eq!(plain, "1: one\n2: two\n3: three\n");
        // Within the recheck window the cached lines are served as they were.
        std::fs::write(&file, "ONE\nTWO\nTHREE\nfour\n").unwrap();
        assert_eq!(code_print(&vfs, &path, 2).unwrap().0, "1: one\n2: two\n3: three\n");
        // After it the new mtime is seen (the write is made to differ by size, and
        // the clock may not have ticked for the mtime, so touch it forward).
        std::thread::sleep(RECHECK + Duration::from_millis(100));
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(later).unwrap();
        assert_eq!(code_print(&vfs, &path, 2).unwrap().0, "1: ONE\n2: TWO\n3: THREE\n4: four\n");
        // No file, no excerpt, and no panic.
        assert!(code_print(&vfs, &dir.join("gone.cfm").to_string_lossy(), 1).is_none());
        assert!(code_print(&vfs, "", 1).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn crlf_is_stripped_and_a_missing_final_newline_is_fine() {
        let l = lines("a\r\nb\r\nc");
        assert_eq!(excerpt(&l, 2).unwrap().0, "1: a\n2: b\n3: c\n");
    }
}
