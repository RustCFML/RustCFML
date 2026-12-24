//! Script ending right after an opening brace must be a parse error. At end of
//! input `advance()` does not move, so `parse_primary` used to re-read the `{`
//! forever and overflow the stack (aborting the process, a `--serve` instance
//! included).

use cfml_script::parser::Parser;

#[test]
fn script_ending_after_open_brace_is_an_error() {
    for src in ["x = {", "x = {a: 1, b:", "x = [", "x = f(", "x = (1 +", "x ="] {
        let src = src.to_string();
        let shown = src.clone();
        let r = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(move || Parser::new(src).parse().is_err())
            .unwrap()
            .join();
        assert_eq!(r.ok(), Some(true), "{shown:?}");
    }
}
