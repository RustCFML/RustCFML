//! A postfix chain (`a.b.c`, `a[1][2]`, `a().b()`) parses in a loop but builds
//! a LEFT-deep tree that the bytecode compiler walks by recursion, one large
//! frame per link. Past `MAX_POSTFIX_TERMS` (2,000) the parser must return an
//! error instead of letting a later walker overflow the stack.

use cfml_compiler::parser::Parser;

fn parse(src: String) -> Result<(), String> {
    // 8 MiB, the real main thread's size: the parser itself must be safe there.
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(move || Parser::new(src).parse().map(|_| ()).map_err(|e| format!("{e:?}")))
        .expect("spawn")
        .join()
        .expect("parser must not overflow the stack")
}

fn chain(link: &str, n: usize) -> String {
    // Script source, as the parser takes it: tag source goes through the tag
    // preprocessor first (and a template that ends inside an expression is a
    // parse error since GH #611, rather than re-reading the previous token).
    format!("x = a{};", link.repeat(n))
}

#[test]
fn postfix_chains_over_the_limit_are_parse_errors() {
    for link in [".b", "[1]", "()", ".b()"] {
        let err = parse(chain(link, 2_001)).expect_err(link);
        assert!(err.contains("chained member accesses"), "{link}: {err}");
    }
}

#[test]
fn postfix_chains_at_the_limit_still_parse() {
    for link in [".b", "[1]", "()"] {
        parse(chain(link, 1_999)).unwrap_or_else(|e| panic!("{link}: {e}"));
    }
}
