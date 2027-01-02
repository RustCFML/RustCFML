# Architecture

[← Back to README](../README.md)

RustCFML compiles CFML source through a pipeline of focused stages, inspired by [RustPython](https://github.com/RustPython/RustPython).

## Compilation pipeline

```plaintext
CFML Source (.cfm / .cfc)
    → Tag front end (tag template → AST)   ┐  each parses the other's islands
    → Lexer → Parser (script → AST)        ┘  (see "Compiler crates" below)
    → Compiler → Bytecode
    → VM → Output
```

1. **Tag front end** — builds the AST of a tag template straight from its tags (`<cfset x=1>` is an assignment node at the tag's own position). No tag is converted to CFScript text; the few tags that stand for scaffolding are built from node constructors shared with the script parser.
2. **Lexer** — tokenizes CFScript source.
3. **Parser** — a recursive-descent parser producing AST nodes (it also reads every script island of a template).
4. **Compiler (codegen)** — walks the AST and emits stack-based bytecode instructions.
5. **VM** — a stack-based bytecode execution engine. The main loop processes bytecode ops, manages scopes, and collects output into a buffer.

## Crate layout

```plaintext
crates/
├── cfml-common/     # Shared types: CfmlValue, CfmlError, Position
├── cfml-coverage/   # Code and branch coverage recorder (optional: the `coverage` feature)
├── cfml-source/     # Positions, lowering names, source scanners (no dependencies)
├── cfml-ast/        # The syntax tree
├── cfml-script/     # CFScript front end: token, lexer, parser
├── cfml-tags/       # Tag front end: tag templates and tag islands → AST
├── cfml-compiler/   # Facade over the four above (the path downstream crates import) + AST-to-value
├── cfml-codegen/    # Bytecode compiler (AST → BytecodeOp)
├── cfml-vm/         # Stack-based bytecode VM
├── cfml-stdlib/     # 400+ built-in functions (feature-gated subsystems)
├── cli/             # CLI entry point + Axum web server
└── wasm/            # WebAssembly target (thin wrapper)
```

## Compiler crates

```plaintext
cfml-source  ←  cfml-ast  ←  cfml-script   (CFScript lexer, parser)
                    ↑              ↑
                    └───────  cfml-tags     (tag front end; parses script with cfml-script)
                                   ↑
                             cfml-compiler  (facade; the one path downstream crates import)
```

| crate | lines (src) | holds |
|---|---|---|
| `cfml-source` | ~430 | `position` (positions, code-point offsets, `SourceLocation`), `marks` (source marks), `lowering` (names tag lowerings and parser agree on), `query_options`, `ext_tags` (extension tag registry), `options` (`FrontendOptions`), `scan` (string/comment/island scanners). No dependencies. |
| `cfml-ast` | ~1,900 | `ast` (the tree), `decl` (shared declaration builders: function, component, property specs), `tag_build` (node constructors both front ends use) |
| `cfml-script` | ~10,800 | `token`, `lexer`, `parser`, `script_tag` |
| `cfml-tags` | ~6,400 | `tag_ast` (+ `loops`, `native`): the front end; `tag_parser`: helpers under it (attribute reading, extents, taglib registry) |
| `cfml-compiler` | ~1,100 | facade re-exports at the old paths (`ast`, `decl`, `tag_build`, `lexer`, `parser`, `script_tag`, `token`, `ext_tags`, `tag_parser`), `tag_ast` (entry points that pass the process-wide coverage setting down when the `coverage` feature is on), `ast_value` (astFromString/astFromPath, needs `cfml-common`), `param_meta` |

The shared declaration and node builders sit in `cfml-ast`, so the tag front end never needs script-parser internals: it builds the same function/component/property nodes the script parser does from the same specs.

### Tag islands and script islands

Source nests in both directions, to any depth: a tag template holds script (`<cfscript>`, attribute expressions, `#...#`) and a script holds tag source (a ``` fence, a *tag island*). Done naively that is a dependency cycle between the two front ends. It is broken by letting one of them drive:

* `cfml-tags` depends on `cfml-script`. The tag front end splits a script around each island, parses the script pieces with the script parser (a placeholder statement stands where an island sits), builds each island itself and splices it in. Nesting is ordinary recursion inside `cfml-tags`, on one context: one depth counter (the 64-level bound, so deep nesting is a clean compile error), the offset base of each level (positions stay the original file's, in code points), and the file name.
* `cfml-script` does not know the tag front end and has no expander callback. A `Parser` handed an island anyway fails with an error that names `cfml_tags::tag_ast::parse_script`; it never skips the island or reads its tags as script text. (An earlier layout injected an expander closure into the parser; once the front end drives script islands the closure has no caller.)
* Entry points that parse source (`compile_file`/include, component loading, `astFromString`, the wasm and worker hosts) call `cfml_compiler::tag_ast::*`, the facade spelling that also passes the process-wide coverage setting (`FrontendOptions`) down: `cfml-tags` reads no global.

`crates/cfml-compiler/tests/island_nesting.rs` drives islands nested 1, 2, 3, 5 and 20 levels (script and tag alternating, multi-byte characters before each island) and slices the source by the innermost node's offsets.

## Key design points

- **Case-insensitive** identifiers, function names, and scope keys, matching CFML.
- **`CfmlValue`** is the core value enum (`Null`, `Boolean`, `Int`, `Double`, `String`, `Array`, `Struct`, `Query`, `Function`, `Component`, `Binary`, …). Arrays and structs are **reference types** with Lucee semantics — aliases share mutations.
- **Ordered maps** (`IndexMap`) back structs and scopes so key order is preserved.
- **1-based arrays**, converted to 0-based for the underlying Rust `Vec`.
- **Output buffering** — output is collected in a buffer, with a stack of saved buffers for nested capture (`cfsavecontent`, `cfsilent`, `cfthread`).
- **Scope resolution order**: `local` → `arguments` → `thread` → `variables` → `cgi` → `url` → `form` → `cookie` → `request` → `application` → `server` → `session`. An explicit scope prefix bypasses the search chain.

For contributing changes to the engine, see **[Testing](testing.md)** and the project [CLAUDE.md](../CLAUDE.md) developer guide.
