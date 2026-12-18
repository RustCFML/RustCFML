//! Tokens carry the char offset of their start and end (PR 2 of the
//! tag-front-end / coverage train). Offsets index the lexed text by Unicode
//! scalar, 0-based, end exclusive.

use cfml_script::lexer::tokenize;

fn spans(src: &str) -> Vec<(String, u32, u32)> {
    let chars: Vec<char> = src.chars().collect();
    tokenize(src.to_string())
        .iter()
        .map(|t| {
            let (s, e) = (t.location.start.offset as usize, t.location.end.offset as usize);
            (chars[s..e].iter().collect::<String>(), t.location.start.line, t.location.start.column)
        })
        .collect()
}

#[test]
fn offsets_slice_back_to_token_text() {
    let got = spans("x = foo(1, \"ab\");\nif (x) { y++; }");
    let texts: Vec<&str> = got.iter().map(|(t, _, _)| t.as_str()).collect();
    assert!(texts.contains(&"foo"), "{texts:?}");
    assert!(texts.contains(&"1"), "{texts:?}");
    assert!(texts.contains(&"if"), "{texts:?}");
    assert!(texts.contains(&"y"), "{texts:?}");
}

#[test]
fn offsets_count_chars_not_bytes() {
    // 'é' and '日' are multi-byte in UTF-8 but one scalar each.
    let src = "a = \"é日\"; b = 1;";
    let toks = tokenize(src.to_string());
    let b = toks
        .iter()
        .find(|t| matches!(&t.token, cfml_script::token::Token::Identifier(n) if n == "b"))
        .expect("token b");
    assert_eq!(src.chars().nth(b.location.start.offset as usize), Some('b'));
    assert_eq!(b.location.start.column, b.location.start.offset + 1, "single line: column == offset + 1");
}

#[test]
fn offsets_across_lines_and_crlf() {
    for nl in ["\n", "\r\n"] {
        let src = format!("a = 1;{nl}b = 2;{nl}c = 3;");
        let toks = tokenize(src.clone());
        let c = toks
            .iter()
            .find(|t| matches!(&t.token, cfml_script::token::Token::Identifier(n) if n == "c"))
            .unwrap();
        assert_eq!(src.chars().nth(c.location.start.offset as usize), Some('c'));
        assert_eq!(c.location.start.line, 3);
    }
}

#[test]
fn offsets_are_monotonic() {
    let toks = tokenize("function f(a) { return a + 1; } // c\n/* d */ x = f(2);".to_string());
    let mut last = 0;
    for t in &toks {
        assert!(t.location.start.offset >= last, "{:?}", t);
        assert!(t.location.end.offset >= t.location.start.offset);
        last = t.location.start.offset;
    }
}
