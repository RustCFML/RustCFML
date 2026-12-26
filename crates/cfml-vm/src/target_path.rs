//! Assignment through a runtime target string that uses brackets:
//! `a[2]`, `s['k']`, `s.list[1].name`, `variables["x"]`.
//!
//! The runtime store (`store_runtime_path`) used to understand dotted paths
//! only, so a result written back to `name="a[2]"` (an extension tag's
//! `name`/`result`/`variable`, or `<cfquery name=>`) was stored under the
//! literal key `a[2]`. Structs and arrays are reference types, so the walk
//! below mutates them in place; the caller commits the root back to its scope.

use cfml_common::dynamic::CfmlValue;
use cfml_common::vm::CfmlError;

/// One step below the root.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Seg {
    /// `.name`, `['name']` or `["name"]`
    Key(String),
    /// `[3]`: a 1-based array position (or a numeric struct key)
    Index(i64),
}

fn ident_end(chars: &[char], mut i: usize) -> usize {
    while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$') {
        i += 1;
    }
    i
}

/// Split `path` into its root name and the steps below it. Only literal
/// positions and keys are accepted: a target is data in an attribute, not code.
pub(crate) fn parse(path: &str) -> Result<(String, Vec<Seg>), String> {
    let chars: Vec<char> = path.trim().chars().collect();
    let bad = |why: &str| format!("Invalid target [{path}]: {why}");
    let end = ident_end(&chars, 0);
    if end == 0 {
        return Err(bad("it must start with a variable name"));
    }
    let root: String = chars[..end].iter().collect();
    let mut i = end;
    let mut segs = Vec::new();
    while i < chars.len() {
        match chars[i] {
            '.' => {
                let e = ident_end(&chars, i + 1);
                if e == i + 1 {
                    return Err(bad("a name is expected after the dot"));
                }
                segs.push(Seg::Key(chars[i + 1..e].iter().collect()));
                i = e;
            }
            '[' => {
                let mut j = i + 1;
                while j < chars.len() && chars[j] == ' ' {
                    j += 1;
                }
                match chars.get(j) {
                    Some(&q) if q == '\'' || q == '"' => {
                        let mut k = j + 1;
                        let mut key = String::new();
                        loop {
                            match chars.get(k) {
                                // a doubled quote is a literal quote, as in a CFML string
                                Some(&c) if c == q && chars.get(k + 1) == Some(&q) => {
                                    key.push(q);
                                    k += 2;
                                }
                                Some(&c) if c == q => break,
                                Some(&c) => {
                                    key.push(c);
                                    k += 1;
                                }
                                None => return Err(bad("an unterminated quoted key")),
                            }
                        }
                        k += 1;
                        while k < chars.len() && chars[k] == ' ' {
                            k += 1;
                        }
                        if chars.get(k) != Some(&']') {
                            return Err(bad("a quoted key must be followed by ]"));
                        }
                        segs.push(Seg::Key(key));
                        i = k + 1;
                    }
                    Some(c) if c.is_ascii_digit() => {
                        let mut k = j;
                        while k < chars.len() && chars[k].is_ascii_digit() {
                            k += 1;
                        }
                        let n: i64 = chars[j..k].iter().collect::<String>().parse().map_err(|_| bad("the position is too large"))?;
                        while k < chars.len() && chars[k] == ' ' {
                            k += 1;
                        }
                        if chars.get(k) != Some(&']') {
                            return Err(bad("a position must be followed by ]"));
                        }
                        segs.push(Seg::Index(n));
                        i = k + 1;
                    }
                    _ => return Err(bad("a bracket holds a literal position or a quoted key")),
                }
            }
            _ => return Err(bad("unexpected character after the name")),
        }
    }
    Ok((root, segs))
}

fn describe(v: &CfmlValue) -> &'static str {
    match v {
        CfmlValue::Struct(_) => "struct",
        CfmlValue::Array(_) => "array",
        CfmlValue::Null => "null",
        _ => "simple value",
    }
}

/// The element a step leads to, if it exists.
fn child(cur: &CfmlValue, seg: &Seg) -> Result<Option<CfmlValue>, CfmlError> {
    match (cur, seg) {
        (CfmlValue::Struct(s), Seg::Key(k)) => Ok(s.get_ci(k.as_str())),
        (CfmlValue::Struct(s), Seg::Index(n)) => Ok(s.get_ci(n.to_string().as_str())),
        (CfmlValue::Array(a), Seg::Index(n)) => Ok(if *n >= 1 { a.get(*n as usize - 1) } else { None }),
        (CfmlValue::Array(a), Seg::Key(k)) => Ok(k.parse::<usize>().ok().filter(|n| *n >= 1).and_then(|n| a.get(n - 1))),
        (other, _) => Err(CfmlError::expression(format!("can't assign through a {}: only a struct or an array has elements", describe(other)))),
    }
}

/// Store `value` at `segs` below `root`, creating missing structs on the way
/// (as a dotted assignment does). A null value removes a struct key.
pub(crate) fn assign(root: &CfmlValue, segs: &[Seg], value: CfmlValue) -> Result<(), CfmlError> {
    let Some((last, walk)) = segs.split_last() else {
        return Err(CfmlError::expression("an assignment target needs at least one step below the variable".to_string()));
    };
    if let (CfmlValue::Struct(_), Seg::Key(k)) = (root, &segs[0]) {
        root.check_struct_writable(&k.to_uppercase())?;
    }
    let mut cur = root.clone();
    for (n, seg) in walk.iter().enumerate() {
        let next = match child(&cur, seg)? {
            Some(v @ (CfmlValue::Struct(_) | CfmlValue::Array(_))) => v,
            Some(other) => {
                return Err(CfmlError::expression(format!("can't assign through a {} at step {}", describe(&other), n + 1)));
            }
            None => match (&cur, seg) {
                (CfmlValue::Struct(s), Seg::Key(k)) => CfmlValue::Struct(s.get_or_insert_struct(k)),
                (CfmlValue::Struct(s), Seg::Index(i)) => CfmlValue::Struct(s.get_or_insert_struct(&i.to_string())),
                _ => {
                    return Err(CfmlError::expression(format!("element at step {} of the target does not exist", n + 1)));
                }
            },
        };
        cur = next;
    }
    match (&cur, last) {
        (CfmlValue::Struct(s), Seg::Key(k)) => {
            if matches!(value, CfmlValue::Null) {
                s.remove_ci(k);
            } else {
                s.insert(k.as_str(), value);
            }
            Ok(())
        }
        (CfmlValue::Struct(s), Seg::Index(i)) => {
            s.insert(i.to_string().as_str(), value);
            Ok(())
        }
        (CfmlValue::Array(a), Seg::Index(i)) => set_position(a, *i, value),
        (CfmlValue::Array(a), Seg::Key(k)) => match k.parse::<i64>() {
            Ok(i) => set_position(a, i, value),
            Err(_) => Err(CfmlError::expression(format!("can't assign key [{k}] of an array: use a position"))),
        },
        (other, _) => Err(CfmlError::expression(format!("can't assign through a {}: only a struct or an array has elements", describe(other)))),
    }
}

fn set_position(a: &cfml_common::dynamic::CfmlArray, i: i64, value: CfmlValue) -> Result<(), CfmlError> {
    if i < 1 {
        return Err(CfmlError::expression(format!("can't set Element at position [{i}]: array positions start at 1")));
    }
    a.set_or_grow(i as usize - 1, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dots_brackets_and_quotes() {
        assert_eq!(parse("a").unwrap(), ("a".into(), vec![]));
        assert_eq!(parse("a[2]").unwrap(), ("a".into(), vec![Seg::Index(2)]));
        assert_eq!(
            parse("s.list[1]['na.me']").unwrap(),
            ("s".into(), vec![Seg::Key("list".into()), Seg::Index(1), Seg::Key("na.me".into())])
        );
        assert_eq!(parse(r#"v["it""s"]"#).unwrap().1, vec![Seg::Key(r#"it"s"#.into())]);
    }

    #[test]
    fn refuses_what_is_not_a_literal_target() {
        for bad in ["a[i]", "a[", "a['x'", "a.", "[1]", "a[1]b", "a[-1]"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
