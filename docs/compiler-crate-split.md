# Compiler crate split: where each file went

[← Architecture](architecture.md)

The front end used to be one crate, `cfml-compiler`. It is now `cfml-source`,
`cfml-ast`, `cfml-script` and `cfml-tags`, with `cfml-compiler` kept as a thin
facade so downstream crates import the same paths. File by file:

```plaintext

crates/cfml-common/src/position.rs          -> crates/cfml-source/src/position.rs      (cfml-common re-exports it)
crates/cfml-common/src/query_options.rs     -> crates/cfml-source/src/query_options.rs (cfml-common re-exports it)
crates/cfml-compiler/src/ast.rs             -> crates/cfml-ast/src/ast.rs
crates/cfml-compiler/src/decl.rs            -> crates/cfml-ast/src/decl.rs
crates/cfml-compiler/src/tag_build.rs       -> crates/cfml-ast/src/tag_build.rs
crates/cfml-compiler/src/ext_tags.rs        -> crates/cfml-source/src/ext_tags.rs
crates/cfml-compiler/src/lexer.rs           -> crates/cfml-script/src/lexer.rs
crates/cfml-compiler/src/parser.rs          -> crates/cfml-script/src/parser.rs
crates/cfml-compiler/src/token.rs           -> crates/cfml-script/src/token.rs
crates/cfml-compiler/src/script_tag.rs      -> crates/cfml-script/src/script_tag.rs
crates/cfml-compiler/src/tag_parser.rs      -> crates/cfml-tags/src/tag_parser.rs
crates/cfml-compiler/src/tag_ast.rs         -> crates/cfml-tags/src/tag_ast.rs
crates/cfml-compiler/src/tag_ast/loops.rs   -> crates/cfml-tags/src/tag_ast/loops.rs
crates/cfml-compiler/src/tag_ast/native.rs  -> crates/cfml-tags/src/tag_ast/native.rs
crates/cfml-compiler/src/ast_value.rs       -> stays (needs cfml-common)
crates/cfml-compiler/src/ast_value/tag_tree.rs -> stays
crates/cfml-compiler/tests/token_offsets.rs, expr_depth_limit.rs -> crates/cfml-script/tests/
crates/cfml-compiler/tests/bool_attr_expr.rs, cfinvokeargument_name_expr.rs -> crates/cfml-tags/tests/
all other crates/cfml-compiler/tests/*      -> stay (they need the facade / cfml-common)
Extracted (not file moves):
  tag_parser.rs scanners (FENCE, skip_script_literal, skip_string, script_end, tag_island_end, MAX_TAG_NEST_DEPTH) -> cfml-source/src/scan.rs  (stage 1)
  tag_parser.rs PROC_* names                   -> cfml-source/src/lowering.rs (stage 1)
  tag_parser.rs MARK_START/MARK_END/BODY_MARK/neutralize_marks -> cfml-source/src/marks.rs
  FrontendOptions                              -> cfml-source/src/options.rs (new; coverage flag passed by caller)
  ast.rs Param::metadata_default               -> cfml-compiler/src/param_meta.rs (stage 1)
New: crates/cfml-compiler/src/tag_ast.rs (facade entry points passing the process coverage setting)
```

Extents, offsets and the AST are unchanged by the move: the golden bytecode test
(`cargo test -p cfml-vm --test tag_ast_golden`) hashes the compiled output of the
whole template corpus and passes unmodified across the split.
