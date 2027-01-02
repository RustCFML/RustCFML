# Code and branch coverage

Coverage is not in the default build, and release binaries do not carry it. Build a binary that has it:

```bash
cargo build --release -p rustcfml-cli --features coverage
```

Then:

```bash
RUSTCFML_COVERAGE=coverage.json rustcfml tests/runner.cfm
RUSTCFML_COVERAGE=coverage.json rustcfml --serve        # rewritten once a second while counts change
```

`RUSTCFML_COVERAGE=<file>` turns recording on and names the report. The report is JSON, the full data: every statement
and every arm with `{line, column, offset}` start and end. Cobertura and LCOV are not written: a file name ending in
`.xml`, `.info` or `.lcov` is refused at start (exit status 2, a message on stderr) rather than filled with JSON; name
the file `coverage.json` (or anything else) and convert it if a tool needs another format.

Off, nothing is emitted or counted. On, the compiler registers every executable statement and every arm of a
decision, emits a `CoverageHit` op in front of each, and the VM counts them (`cfml_coverage`). Programs compiled
for coverage skip the disk bytecode cache, and `--warm` is refused (exit status 2) while coverage is on.

The report is written to a sibling file and renamed into place, so a reader never sees part of it (a name that is a
link, a pipe or a device is written through). A process that compiled nothing (`--version`) leaves it untouched.

## An optional crate: the `coverage` feature

Coverage is its own crate, `cfml-coverage` (the recorder: the registry of sites, the hit counters, the per-request
views, the report), and everything that depends on it sits behind the `coverage` cargo feature. The CLI binary
has it only when built with `--features coverage`; the wasm crates (`rustcfml-wasm`, `cfml-worker`) never ask for it.

| crate | with `coverage` | without it |
|---|---|---|
| `cfml-coverage` | the recorder | not in the dependency graph at all |
| `cfml-source`, `cfml-tags`, `cfml-compiler` | `FrontendOptions::coverage`; the tag front end builds the tag markers and exact extents the recorder reads; `process_options()` asks the recorder | the field does not exist; the front end builds what an ordinary compile builds |
| `cfml-codegen` | `src/coverage.rs`: registers sites and emits the probes | `src/coverage_off.rs`: the same entry points as empty `#[inline(always)]` functions; `compiler.rs` is identical in both builds and its call sites compile to nothing |
| `cfml-vm` | the three op handlers, the `lucee-coverage` provider (`coverage_provider.rs`, the `/luceecoverage` mapping, the Java class), thread-seed adoption, `BytecodeCache::invalidate_file` | the three ops are `unreachable!()`, the provider class names the missing feature |
| `rustcfml-cli` | `RUSTCFML_COVERAGE`, the report file, `coverage.enabled`, per-request scope and thread adoption | `RUSTCFML_COVERAGE` and `coverage.enabled` stop the process with an error (below) |

`BytecodeOp::CoverageHit` / `CoverageCond` / `CoverageNotNull` are declared in every build, so the serialized index
of every other op does not depend on the feature. A build without the feature never emits one. Nothing can load
one either: the only way bytecode enters a VM other than from the compiler is the disk cache, and a cache entry that
holds a coverage op is rejected as a miss in such a build (a build with the feature never writes a coverage-compiled
program to the cache in the first place).

### A build without the feature does not ignore a request for coverage

* `RUSTCFML_COVERAGE=<file>` set (and non-empty): the process prints
  `error: RUSTCFML_COVERAGE is set, but this RustCFML binary was built without the `coverage` cargo feature ...` on
  stderr and exits with status 2. No report is written.
* `coverage.enabled: true` in a configuration (`.cfconfig.json`, `--cfconfig`, or the server's): the same error
  (`error: coverage.enabled is set in the configuration, ...`), exit status 2, at the point the configuration is applied.
* `createObject( "java", "io.github.xdecock.luceecoverage.Coverage" )` throws
  `the lucee-coverage provider is not available: this RustCFML binary was built without the `coverage` cargo feature`.
* `new luceecoverage.<Component>()` fails as any component that is not found does: the `/luceecoverage` mapping is
  not registered.
* With nothing asking for coverage the binary runs as an ordinary one. The suites that look for the provider
  (`stdlib/test_coverage_provider.cfm`, `stdlib/test_coverage_lucee_counting.cfm`) find it absent and report their
  own "skipped" line, as they do on a coverage-capable binary that was not asked to measure: the guarantee that
  the provider works is the CLI test targets below, which only exist in a build that has it.

### Tests

* `cfml-coverage`: its own unit tests, `tests/coverage_requests.rs` and the `coverage_bench` timing test, in every
  `cargo test --workspace`.
* `cfml-vm`: the `coverage`, `coverage_property` and `coverage_tag_statements` targets carry
  `required-features = ["coverage"]`. A run with the feature off does not list them (cargo says so), and
  `cargo test --workspace` is such a run. The gate therefore also runs, with the feature:
  `cargo test -p cfml-vm --features coverage` and `cargo test -p rustcfml-cli --features coverage`.
* `rustcfml-cli`: `coverage_fixtures`, `coverage_provider`, `coverage_recompile` and `coverage_requests` are
  compiled only `#[cfg(feature = "coverage")]`; `coverage_absent` is compiled only without it and asserts the three
  refusals above.
* A plain `cargo test --workspace` exercises the build without the feature.

Tag templates are built by the tag front-end (`cfml_compiler::tag_ast`), which tells a decision of the template's own
from the `if` / `try` scaffolding a tag stands for (a `cfparam` / `<cfargument>` default test, a lock's acquire test,
a transaction's commit/rollback `try`), so branch figures are the template's. Declarations are built by the same
builders for script and tags (`cfml_compiler::decl`).

## What is a decision

Measured the way lucee-coverage does, so figures compare across the two engines:

- `if` / `else if` / `else` (and `<cfif>` / `<cfelseif>` / `<cfelse>`): one decision per condition, two arms each: the
  condition's body and "not taken" (the next `else if`, the `else`, or the implicit else). An explicitly empty body is
  not measurable and is left out.
- `switch` / `<cfswitch>`: one decision, an arm per `case` body and the default (an implicit default counts). A stacked
  empty `case 1: case 2: body` label has no body of its own and is not counted.
- loops (`for`, `for in`, `while`, `<cfloop>`): one arm, "body entered".
- `try`: measured by its `catch` arms. `finally` is not a decision. `do`/`while` is not a decision (it always runs once).
- the decisions inside expressions: see below.

Decisions the tag lowering invents (a `cfparam` default test, a lock's acquire test) are not measured.

## Expression decisions (`&&`, `||`, `?:`)

`capabilities()`: `expressions: true`, `spans: true`, `exactCounts: true`. They are measured the way the contract
(sections 4, 10.1 to 10.3) defines them, from the AST: the compiler registers an arm site where each operand or result
is evaluated, and emits a probe there (only when coverage is on; the bytecode of a program compiled without coverage is
unchanged).

- **`a && b` / `a and b`, `a || b` / `a or b`: two decisions.** `kind: "and"` (or `"or"`): the left operand with arms
  `left true` / `left false`, and the right operand with `right true` / `right false`, each with its own `reached`. The
  `span` of each is its operand (`hits` = `reached`, no `arm`); the `condition` of both is the whole `a && b`.
  `a && b && c` is the nested decisions of `(a && b) && c` (four of them). For this, coverage compiles each `&&` / `||` on
  its own instead of flattening a chain of one operator.
- **Ternary** `t ? x : y`: arms `then` / `else`, `reached` their sum, spans = the two results (`arm: "then"` /
  `"else"`); `condition` runs from the start of `t` to the end of `y`.
- **Elvis** `a ?: b` (and `a ?? b`): arms `left` (the value was there: not null) / `right` (the default ran: left was null,
  or evaluating it raised, which `?:` absorbs); spans = the left side (`hits` = `reached`) and the right side
  (`arm: "right"`).
- **`line`** is the first line of the innermost statement the expression is in (an `else if` has its own; the condition
  of a `do { } while ( )` is on its own line), as in the Java analysis. Order: by `line`, then by where the decision's first
  span starts.
- **Spans and conditions** are the AST's extents (code points, `to` exclusive), completed by the provider against the
  source: blanks trimmed and the brackets that enclose a part kept with it (`a || ( b )`: `( b )`). A range outside the
  file is dropped, never guessed. Blanks and `//` / `/* */` comments between a part and its brackets are looked through
  (a bracket group with a comment inside is one span, comment included; a quote or a bracket in the comment makes no
  difference).
- **Tags.** `<cfif a and b>`, `<cfelseif>`, `<cfset x = a ? b : c>`, `<cfreturn>`, `<cfloop condition=...>`, `<cfswitch
  expression=...>` and `#...#` in output are read at their place in the template when coverage is on, so their parts
  have true extents (a template compiled without coverage is positioned as it always was). A body that is not found
  verbatim in its tag (a comment stripped from it, `##` unescaped) falls back to the extent of the tag, and a decision whose
  parts cannot be told apart that way is not registered rather than invented.
- Not decisions: `xor`, `eqv`, `imp`, `!` / `not`, `?.`, comparisons. A decision that could not be placed (no statement
  around it, no extent) is not registered.
- **Deviation from lucee-coverage:** the header of a classic `for ( ; ; )` is not measured (it is not on Lucee either);
  a `for ... in` collection expression is measured here and withheld there. The JVM-specific
  `jump-count-mismatch` and `string-expression` reasons do not occur: a `<cfloop condition="a and b">` string is a loop
  condition like any other and has no `and` decision.
- **Checked against Lucee 7.1's own listing** (`crates/cli/tests/coverage_fixtures.rs`, `expression_decisions_match_lucees_listing`:
  the same sources and calls as Lucee's `test/branches/expressions`, 399 decisions): all but the ones named in the test's
  list are identical, and each of those has its reason there: Lucee counts UTF-16 units where this engine counts code
  points (`Astral.cfc`); Lucee withholds a `null` literal's span, an interpolated string's span and the decisions of
  `try` / `finally` shapes (`jump-count-mismatch`) and string conditions (`string-expression`), all of which are measured
  here; `::` static access is not supported here (the left side raises); and Lucee puts a ternary spread over lines on the
  line of its `?`. Not run against a live Lucee by this engine's tests: the listing is the checked-in `expected.txt`.

## Reading the JSON

`branches[].arms` is the engine's own view (an `if` chain is one flat decision: `then`, `elseif`, ..., `else`); the provider API
(`branches()`) regroups it into the per-condition decisions above. `hits` of an arm counts entries into its
body; a `switch` case reached by falling through from the previous case counts as reached.

## Known gaps

- Each compilation of a file registers its own set of sites (merged by position in the report), so a long-running
  dev server that recompiles a file repeatedly grows the recorder until `recompile( path )` drops that file's sites
  (an empty slot of a few dozen bytes per compilation stays).
- An explicit empty `else` is not measured, so falling into it is not counted in the previous condition's "not taken".
- A `finally` reached through an early `return` does not count its arm (its statements are still counted).
- A loop's "not entered" is the arm's zero count, not a second arm.
- A tag is ONE counted statement, at the tag's position, hit once per execution of the tag, whatever it lowers to
  (a `<cfloop>`'s setup and cursor moves, a lock's acquire call and `try`, a transaction's commit and rollback, a
  `cfparam` default test, a `<cfcase>`'s `break`): the front-end marks all of that *generated* (`SourceLocation::generated`:
  the line is kept, so an error inside it still names the tag, but coverage does not count it). A grouped
  `<cfoutput query group=>` is counted at the outer tag and, for its nested `<cfoutput>`, at the nested tag.
- Markup between tags is a statement where its first visible character is; whitespace alone is not one.
- A `property` declaration of a component (`property name="x";`, `property string x;`, `<cfproperty ...>`) is a statement of its
  pseudo-constructor, as in lucee-coverage's agent (`PseudoScript.cfc` line 5): counted at the `property` text (the tag, for
  `<cfproperty`), in source order with the statements around it, once per instance created. A child that `extends` a parent
  credits the parent's properties once per child instance too (and a child's redeclaration does not remove the parent's hit);
generated accessors add no statement; an interface has none. Constant defaults (`property a = 1;`) and computed ones alike
are hit once per instance: with coverage on, a component that has counted properties is not built from the cached
"declaration-only" prototype, so the hit really runs in the pseudo-constructor on every `new`. A property is never a decision.
Where the statement is keyed (`fileHits` offsets) follows one observation of lucee-coverage's agent on Lucee 7.1.2 (not pinned
by a fixture): the `<` of `<cfproperty`, but for the script form the first token after the `property` keyword (`name` in
`property name="x";`); the span runs to the end of the declaration. The choice is `cov_property` in `cfml-codegen`.

The fixtures and the expected listings of lucee-coverage's own checks (`test/branches` and `test/branches/statements`) run
here through `crates/cli/tests/coverage_fixtures.rs`: the hits of every executable line, every decision's `reached` and
arm counts, the partial lines and the pseudo-constructor lines are compared with Lucee's listing, and each difference is
named in that test.

### What counts as a statement (Lucee 7.1.2 / 8.0.0 rules)

Measured with lucee-coverage's agent (identical on 7.1.2.195 and 8.0.0.310), pinned by
`tests/stdlib/test_coverage_lucee_counting.cfm` and its fixtures in `tests/coverage_provider/lucee_counting/`:

1. **Argument defaults are never statements**: `<cfargument default=...>` (literal, `#expr#`, multi-line, empty) and a script
   parameter default (`function f( x = now() )`) record nothing; only the function body counts. The tag's generated
   `if ( isNull( arguments.x ) ) { arguments.x = ... }` carries generated locations (`tag_ast/native.rs`, `argument_default`).
   `<cffunction>`, `<cfcomponent>`, `<cfargument>`, `<cfelse>` and `<cfcatch>` are not statements either.
   **Engine difference, not a bug:** Lucee's newer agent (lucee-coverage build 0e212b8 and later) logs an *expression*
   default (`= now()`, `= []`, `= {}`, `= variables.x`) as a statement on the line where it starts (a constant default
   stays unlogged); this engine counts none, so `capabilities().quirks` carries `default-arguments-unlogged`. The empty
   and filled collection literals are literals in our tree (`astFromString`: `[]` is an `ArrayExpression`, `{}`, `[:]`,
   `[=]` and `[a:1]` a `StructExpression` with `ordered`; the exception is `[a=1]`, which our parser reads as an
   `ArrayExpression` holding an assignment) and none is evaluated for coverage. Pinned for script and tag forms,
   single and multi-line, in `test_coverage_lucee_counting.cfm` (`ArgCollections*.cfc`).
2. **`<cfscript>` and plain `<cfoutput>` are statements**, keyed at the `<` of the opening tag; `</cfscript>`, `</cfoutput>`
   and `</cfif>` are not (`tag_ast.rs`: a `tag_marker`, built only when coverage is on, so the bytecode without coverage is
   unchanged).
3. **Output text is recorded in chunks** that end only at a `#expr#` (or a tag): an escaped `##` does not start a new chunk, and
   a chunk is keyed where its first visible character is (a line of literal text or `##` alone is no key). Text after the last
   `</cfoutput>` is a chunk of its own.
4. **Dead code is dropped**: statements after a `return`, `break` or `continue` of the same block get no site and register no
   decision. Statements after a `throw`, the body of a constant `if ( false )` / `if ( true )`, and code after an `if`
   that always returns are kept, with 0 hits (`compile_stmts` in `cfml-codegen`; the dead statements are still compiled, only
   uncounted).
5. **A `static { }` block is counted like any other code** (agent 5ef8ffc; identical on 7.1.2 / 8.0.0): its statements are keys
   (a multi-line assignment at its first line, `} else {` is not one), an `if` inside it is a decision, and the hits are
   per class initialisation, not per instance: two `new Child()` give the block one hit, and the parent's block runs once, when
   the child is first created. Loading a class (`getComponentMetaData`, `createObject` without init, `Cls::sf()`) runs the block.
   A block that ran before `begin()` has its lines as keys with 0 hits. `capabilities().quirks` carries no static word
   (`default-arguments-unlogged`, `do-while-not-a-decision`, `import-unlogged` only): the block is logged. Pinned in `test_coverage_lucee_counting.cfm`
   (Static, StaticA, StaticChild/P/C, StaticLoaded1-3, StaticPre). The block is compiled with the method-body hooks
   (`compile_stmts`) and runs when the VM first builds the class's static scope.
   A `static { }` block that throws (`StaticThrow.cfc`) raises on the class's first load and the class is initialised from then on
   (known-issues §132), so `run()` is reached twice, as on Lucee.

### Where this engine and Lucee's listings differ

- **A multi-line `property` declaration** (open): keyed here at the first token after the keyword (the property's name, on the
  next line); on Lucee's listing of the same TestBox tree the line is the `property` keyword's own. TestBox evidence:
  `mockutils/MockGenerator.cfc`, ours line 19, Lucee's line 18. Single-line properties agree. Not confirmed on a probe fixture.
- **A multi-line postfix `++`** (open): a statement such as `variables.a[ variables.b[ id ][\n "x" \n] ]++;` spread over several
  lines is keyed here at the line where the statement starts; Lucee lists the line of the `++`. TestBox evidence:
  `TestResult.cfc`, ours line 490, Lucee's line 492. Not confirmed on a probe fixture.
- **The key of a script `return`** is the keyword here, the position just after it on Lucee (`fileHits` offsets of the
  `PseudoProp*` fixtures). Lines and hit counts are the same; only the offset key differs. Also a follow-up.
- **A `thread { }` body does not see its function's `arguments`** (`Engine.cfc` line 25): the engine's thread ends in an
  error on `arguments.n`, so the `if` inside it is reached but never decided; Lucee decides it. That is the engine's
  thread semantics, not the recorder's.
- Not statements (as on Lucee): the `do` keyword, the `while ( ... )` that ends a `do`, the `for ( init; ...)` init (the
  `for` is one statement; its body statements count where they are), `else`, `case` labels, closing braces.

## Enabling it

Coverage is off unless the process is configured for it, and then the engine behaves as it always did: nothing is
instrumented, no counter exists, and the provider below does not exist (see "When it is off"). Two ways in:

- `RUSTCFML_COVERAGE=<file>` (above), which also names a report;
- `coverage.enabled` in `.cfconfig.json` (next to the script, the working directory or the executable; for `--serve`
  and embedded binaries the same file as the rest of the configuration), with no report:

```json
{ "coverage": { "enabled": true } }
```

Either one instruments every file the process compiles **from boot**, and counts from boot. `Coverage.start()` clears
the counts and counts again, so a file loaded before `start()` (a framework bootstrap, a cached bytecode) is already
instrumented: it reads as its executable lines with whatever ran since `start()`. There is no "compiled without
probes" state in a configured process.

**When it is off** (the default): `createObject( "java", "io.github.xdecock.luceecoverage.Coverage" )` fails as any
Java class the engine has no shim for (TestBox's `isProviderAvailable()` therefore falls back to its default
provider), `luceecoverage.Coverage` does not resolve (no mapping), and `start()` could never switch instrumentation on
in such a process. **Sandbox:** with `--sandbox` / `security.sandbox` the provider does not exist either, even when
coverage is enabled: `lines()` / `branches()` read source files by path and the component is written to the temp
directory, both of which a sandbox refuses.

## The lucee-coverage provider (TestBox)

The same recorder answers the *branch coverage provider contract* of
[lucee-coverage](https://github.com/xdecock/lucee-coverage), whose first consumer is TestBox's
`CoverageGeneratorLuceeCoverage`. Statement decisions only (see "What is not measured").

**Run time.** `createObject( "java", "io.github.xdecock.luceecoverage.Coverage" )` is a shim with `start()` and `stop()`:

- `start()` clears every count and starts counting. It cannot turn instrumentation on: that is the process's
  configuration (above).
- `stop()` stops counting. The sites of what was compiled stay registered, so `lines()` / `branches()` still read
  them; a file compiled after `stop()` is still instrumented and reads as its lines with 0 hits.
- `reset()` clears the counts and keeps recording; `countsJumps()` is `false`.
- `RUSTCFML_COVERAGE=<file>` still switches recording on for the process, as before (and a `stop()` in the script ends it).

**Analysis.** The component `luceecoverage.Coverage` is embedded in the binary (`cfml/luceecoverage/Coverage.cfc`) and
mapped at `/luceecoverage` (written under the temp directory the first time it is asked for; it needs no mapping of
yours, and you must NOT map `/luceecoverage` to lucee-coverage's own CFML, which needs Lucee). It is a thin CFC over
the shim, so it works under `--serve` and on the CLI alike. Where the temp directory cannot be written (a read-only
file system, wasm) the component does not resolve; map the `cfml/luceecoverage` folder of the source tree instead.

```cfml
a = createObject( "component", "luceecoverage.Coverage" ).init( root = parentOfFolder, mapping = "/virtual/path", source = "folder" );
a.capabilities();                 // see below
a.lines( path );                  // { "12": 3, "13": 0 } line (a STRING) -> hits, executable lines only
a.branches( path );               // [ { kind, line, reached, arms: [ { label, hits, measurable } ], spans: [ { from, to, hits, arm? } ], condition? } ]
a.getBranchesNotMeasured( path ); // [ { line, reason } ]
a.partialLines( path );           // [ { line, reason: "statements-not-run", statements, notRun } ]
a.fileHits( path );               // { offsets: { "<offset>": hits }, crc32, instrumented }  (engine recorder profile, below)
a.recompile( path | [ paths ] );  // forget the recording and the cached compilation: how many files had anything to drop
a.unmeasuredFiles();              // [ path ]: compiled files with nothing to log
```

`init`'s `root`, `mapping`, `source`, `include`, `exclude`, `level` and `analysis` are accepted and kept; paths here are
absolute and the engine compiles the page itself, so none is needed.

- `lines( path )` compiles the page when nothing ran it, so a file that never ran lists its executable lines with 0.
  Keys are strings. Statements add up on the line they start on. A decision on a line with no statement of its own
  (`} else if (b) {`) adds that line, with as many hits as the decision was reached. It throws an error of type
  `lucee.coverage.page` when the file does not compile, when the file changed since it was measured, or when the path
  does not exist.
- `branches( path )`: `if` (`then` / `else`), `switch` (`case` ... `default`), `loop` (`body`), `catch` (one arm per
  `catch`). An `else if` is its own decision on its own line. An arm with no body to count is kept and marked
  `measurable: false`. Ordered by line, then source order. `[]` for a file that does not compile, does not exist,
  or changed since it was measured (CRC-32 of the raw bytes, compared at every call).
- `reached` is how often the statement that holds the decision was reached: the hits of the one counted statement that
  starts where the decision starts (the `if`, the loop, the `try`, the `switch`). It is exact for loops and `catch` too
  (a loop's `reached` is its entries, `body` its iterations), and for an `if` with an empty arm; for the `else if` of a
  chain it is how often the condition before it was false. `-1` only when no single statement is found at the decision's
  start (nothing is invented).

`capabilities()` as returned:

| field | value | why |
|---|---|---|
| `apiVersion` | `1` | the contract's |
| `branches` | `true` | the engine parses its own sources |
| `expressions` | `true` | `&&`, `\|\|`, `?:` / `??` carry probes (see "Expression decisions"); no `expressionsReason` |
| `spans` | `true` | expression decisions carry spans; statement decisions have none (a `condition`, below) |
| `offsets`, `offsetUnit` | `true`, `"codepoint"` | `fileHits()` keys and `condition` offsets are 0-based **code points** of the source, a BOM not counted |
| `recorderProfile` | `"engine"` | the recorder profile of the contract (section 10.6): counts are the engine's, by statement start offset |
| `fileHits`, `recompile` | `true`, `true` | the two methods below |
| `partialLines` | `true` | `partialLines( path )` is computed from the statement counts (below), checked against Lucee's listing on script and tag fixtures |
| `exactCounts` | `true` | every probe takes the recorder's lock; no count is approximate |
| `perRequest`, `perRequestAuto` | `true`, `true` | per-request coverage, below |
| `recorder` | `"ok"` | |
| `limits` | `[]` | |
| `parser`, `analysis` | `"engine"`, `"native"` | `engine` = the engine's own parser (not Lucee's compiler or `astFromPath`); `native` is a new word for `analysis`. The engine's identity is the `engine` field |
| `astFromPath` | `true` | the engine has the BIF (the analysis itself reads the compiler's own sites, not that tree) |
| `lucee`, `version`, `engine` | `""`, the engine's version, `"rustcfml"` | informational |

## AST quirks (`capabilities().astQuirks`)

`capabilities().astQuirks` (contract v2 3.7; Lucee's AST quirks are listed in contract v2 4.4, last note) names the
position quirks of **our own** tree, the one `astFromString` / `astFromPath` return. RustCFML owns its parser, so the
list is stated, not detected, and it is true of this tree whatever Lucee does. The field is present whenever `branches` is true (our AST is always available; contract 3.7's presence rule), so always here, and only words found present are listed (a word we cannot decide would be left out). Value today:
`[ "ast-else-if-spans-chain", "ast-lowered-tag-shares-extent", "ast-node-without-position", "ast-update-expression-node" ]`. Sorted, no duplicates; an empty array would mean "none known", not "exact".

| word | here | evidence (probe, observed offsets: 0-based, `end` exclusive) |
|---|---|---|
| `ast-extent-trailing-whitespace` | false | `x = 0   ;` right operand reads `0`; `y = true ;` reads `true`; `z = n ;` reads `n` |
| `ast-statement-starts-after-keyword` | false | `if ( a ) { b = 1; }` + blank lines + `// c`: starts at 0 (`if`), ends at its `}`; `for` / `while` / `switch` start at their keyword |
| `ast-child-before-parent` | false | `while ( i++ < n ) { }`: the binary expression is 8-15 (`i++ < n`), its left `i++` 8-11; prefix `++j` 22-25 |
| `ast-node-without-position` | **true** | a `BlockStatement` (`if`, `function`, `while`, `try`, `catch`, `finally`, `closure`, `switch` consequent, `component` body) has no `start` / `end`; `foo.bar( 1 )` has a callee `MemberExpression` and a method-name `Identifier` with none; a `catch` parameter `Identifier` has none; a tag-mode `Attribute` has none. The tag-mode `Attribute` and the value of a bare declaration attribute (`singleton`) also have none. A scan of every template and component under `tests/` (1,777 files, before the declaration attributes became positioned) finds positionless nodes only of the types `BlockStatement`, `MemberExpression`, `Identifier`, `Attribute`, `CatchClause` and `StringLiteral` (the last two in tag-mode / lowered constructs, not characterised further) |
| `ast-new-and-closure-span` | false | `c = new a.b.X( 1 );` the `NewExpression` is 52-66 and reads `new a.b.X( 1 )`; `function( a ) { return a; }` starts at `function` |
| `ast-member-first-part-only` | false | `this.name` 0-9, `a.b.c` 15-20, `a[ 1 ]` 40-46, `obj.m( 2 ).n` 56-68 (the call `foo.bar( 1 )` 26-38; its callee is the positionless node above) |
| `ast-column-base-differs` | false | `column` is 0-based on every line: a statement after two blanks on line 2 is column 2, after a tab on line 3 column 1 |
| `ast-call-extent-before-semicolon` | false | `foo( 1 ) ;` reads `foo( 1 )` (29-37), same as `foo( 1 );` |
| `ast-do-while-without-start` | false | `do { x++; } while ( x < 3 );` has a start (its `do`) and spans through the `;` |
| `ast-var-children-without-position` | false | a `var` declaration has no identifier child: `name` is a plain string field; the declaration (`var z = 1` 15-24) and its initialiser are positioned |

| `ast-else-if-spans-chain` | **true** | `if ( a ) { b = 1; } else if ( c ) { d = 2; } else { e = 3; }`: outer 0-60, the `alternate` (a positioned `IfStatement`) 20-60 reads `else if ( c ) ... }` (kept by decision: it is a true extent of the nested `if`) |
| `ast-unary-plus-without-node` | false | `x = +y;`: the right side is a `UnaryExpression` 4-6 reading `+y` (operator `UNARY_PLUS`) holding the `Identifier` `y` 5-6; the assignment is 0-6 |
| `ast-update-expression-node` | **true** | `x++; x--; ++x; --x;` are four `UpdateExpression` nodes (`operator`, `prefix`), each covering its whole increment; Lucee 7.0 gives `UnaryExpression`, 7.1 / 8.0 `UpdateExpression` |
| `ast-lowered-tag-shares-extent` | **true** | for the script-form tags still lowered: `transaction { x = 1; }` is an `OutputStatement` whose synthetic call and `Identifier` read the whole 0-22 text (also `mail`, `query`, `http`, `zip`, `invoke`, `storedproc`; a script `loop` is the lowered `for` / `while`). The tags a script statement lowers to scaffolding are **not** in this list any more: see "Script-form tags as `CFMLTag`" below |

### Script-form tags as `CFMLTag`

A script statement for `param`, `lock`, `savecontent`, `setting`, `thread`, `abort`, `exit` and the call-shaped tag
statements (`content`, `application`, `header`, `flush`, `location`, `cookie`, `log`, `htmlhead`, `htmlbody`, `dbinfo`,
`module`, `execute`, `image`, `directory`, `file`, `zip`, `dump`, `admin`, the tags an extension provides and the engine
does not implement) is reported as the `CFMLTag` Lucee reports (`isBuiltIn`, `name`, `nameSpace`, `fullname`,
`attributes`, and a `body` `BlockStatement` for a tag with a block), not as the `if` / `try` / `__cf*` call the compiler
runs. The tag's attributes are the SOURCE ones: each is a positioned `Attribute` (name lower-cased, `separator`, `value`
a positioned literal or expression), in source order, so `thread`'s `action=` and the quoting survive. Extent, from the
Lucee corpus (562 files, 40 `abort`, 445 `param`, 16 `lock`, 9 `setting`, 1 `thread`, 39 `savecontent` ...):

| form | extent starts at | ends after |
|---|---|---|
| `param name="x" default=1;`, `param x = 1;`, `cfparam( ... );` | the first attribute | the `;` |
| `setting requesttimeout=60;`, `location url="x";`, `module template=...;` (keyword form) | the keyword | the `;` |
| `cfsetting( ... );` style call form, `cflock( ... ) { }` | the first attribute (the `)` stays inside) | the `;` / the `}` |
| `lock ... { }`, `thread ... { }`, `savecontent ... { }` | the keyword | the `}` |
| `abort;`, `exit;` (no attributes) | the `;` | the `;` |

`param x = 1;` is one `Attribute` named `x` holding the default, and `param numeric y = 2;` adds a `type` attribute (the
Lucee form of the shorthand was not sampled). Only the statement-level forms are tags: `cfsetting( ... )` written as a
function call (not a statement) is still a `CallExpression`, a bare `flush;` is an `Identifier`. Still lowered (the
word above): `transaction`, `mail`, `query`, `http`, `zip` (call form with a body), `invoke`, `storedproc`, `loop`,
`silent`, `procparam` and the other child tags of those. The value layer builds the tag from a record the parser keeps of
the source attributes (`crate::script_tag`, switched on only while `astFromString` / `astFromPath` parse); the body is
found in the lowered statement, which is what the compiler still compiles, so bytecode and coverage are unchanged.

Lucee also reports script `break`, `continue`, `rethrow` and `throw` as `CFMLTag` (extent the `;` for the first three,
` ("msg");` for `throw`); this tree keeps `BreakStatement`, `ContinueStatement`, `RethrowStatement` and `ThrowStatement`,
which include their `;` (the same end as Lucee's). The call forms `throw( a=1 );` and `cfthrow( ... );` are a
`CallExpression` on Lucee, ending at the `)` like every call statement (151 corpus samples), and the same here: the call, its
callee `Identifier` and the statement stop before the `;`. A `var x = 1` is an `AssignmentExpression` on Lucee and a
`VariableDeclaration` here; both end before the `;` (`var x;`, with no value, includes it on both).

The probes are pinned in `tests/stdlib/test_ast_quirks.cfm` (each reported word, and for the words left out a short
assertion that the tree is exact for that case); the field itself (array, sorted, no duplicates, contract words only,
the exact list) in `tests/stdlib/test_coverage_provider.cfm`.

Two repros reported by cfernobyl (the mutation tester), `03_postfix_extent.cfs` and `04_boolean_attribute_extent.cfs`
(observed on Lucee 7.0.4.18), describe Lucee's tree: a binary expression `i++ < n` whose end takes the blank before the
`)` and whose start is the `++`; a boolean literal whose extent takes the blank after it, and an attribute literal
(`accessors=true`) that is a node on Lucee. Here the extent is exact (`i++ < n` ends before the blank and starts at `i`;
`true` reads `true`) and `accessors=true` is a positioned `Attribute` node of the `ComponentDeclaration` (`attributes`;
the boolean `accessors` field stays) whose `value` is a positioned `BooleanLiteral` reading `true`: the same holds for
`property` and function headers. Lucee's extent takes the blank before the `{`; ours stays tight, so repro 04's three
extent assertions that count the blank stay failing by design (the count of positioned boolean literals, three, passes).
`Attribute` nodes of declarations: `name` as written, `separator` `"="`, `value` (a `StringLiteral` for a quoted string or an
unquoted word such as `cascade`, whose extent has no quotes; `BooleanLiteral`; `NumberLiteral`). A bare attribute
(`singleton`) has no value text: `value` is an unpositioned `BooleanLiteral` `true`, `separator` `""` and `bare` is `true`
(information kept, nothing invented as a position). Interface headers and positional `property string name;` keep no
attribute nodes (nothing is written as `key=value`). Tag-mode `Attribute` nodes are unchanged (still unpositioned).
They are recorded as documented differences in `test_ast_quirks.cfm`, not made to pass.

### Node shapes that differ from Lucee's (documented, not astQuirks words)

- **A script expression statement is its expression, bare.** `x = 1;`, `foo();`, `x++;`, `++x;`, `z;` are an
  `AssignmentExpression`, `CallExpression`, `UpdateExpression`, `UnaryExpression`, `Identifier` directly in the body, as
  Lucee lists them (Lucee wraps only output text and `#..#` in an `ExpressionStatement`; so does a template tree here).
  What the old wrapper carried is kept: its extent equalled the expression's (14,621 of 14,621 nodes of the repository's
  templates), except for a parenthesised statement (`(foo());`), where the wider extent is now `statementStart` /
  `statementEnd` on the expression. A script-form tag (`abort;`, `exit;`, `location url="x";`) is a bare `CallExpression`
  whose extent includes the `;` (the wrapper's did too).
- **An output interpolation `#arrayLen( items )#` in a template** is an `ExpressionStatement` wrapping a `CastExpression`
  (`string`), both spanning exactly the text between the hashes, `arrayLen( items )` (Lucee: 1,319 of 1,319 corpus samples),
  so the hash signs are outside the statement. Template text nodes keep their own extents. The coverage statement is keyed at
  the same place (`fileHits` offsets: the first character after the `#`, which is also where Lucee keys it), so an
  interpolation at code point 12 is key `13`; lines, partial lines and decisions do not move.
- **`x++`, `x--`, `++x` and `--x` are an `UpdateExpression`** (`operator` `++` / `--`, `prefix` true for `++x` / `--x`): the
  contract word `ast-update-expression-node`, emitted in `astQuirks`. Lucee 7.0.x reports a `UnaryExpression` (operator
  `PLUS` / `MINUS`, `prefix: false` for the postfix forms, starting at the `++`: that start is `ast-child-before-parent`, false
  here); Lucee 7.1 and 8.0 report an `UpdateExpression` too. A consumer keyed on types reads both. The `prefix` forms used to be
  a `UnaryExpression` here; they are an `UpdateExpression` now so the word is true of all four.
- **A unary plus is a `UnaryExpression` with operator `UNARY_PLUS`** at the `+`. Lucee 7.1 / 8.0 also positions a node
  there; its operator spelling was not probed (probably `PLUS` with `prefix: true`, which is also its `++x`), so we do not
  claim it. `PLUS` here is the binary operator.
- **A `-` against a number is one `NumberLiteral`** (`-3600`, raw `"-3600"`); `- 3600`, `-(3600)`, `-x` and `- -3`'s outer
  minus stay a `UnaryExpression` `NEGATE`.

### Proposed words (not emitted)

None at present. The three words that were proposed here (`ast-else-if-spans-chain`, `ast-unary-plus-without-node`,
`ast-lowered-tag-shares-extent`) are contract words now (3.7, thirteen, then `ast-update-expression-node` as the fourteenth); the first and the last are emitted, the second is
false since the unary plus became a node. The alignments of this branch (negative literal, declaration attribute nodes,
unary plus, bare expression statements) lose no information, so none needed a word: the one place a wider extent would
have been dropped, a parenthesised expression statement, is kept as `statementStart` / `statementEnd` (see above).
The increment node type (`UpdateExpression` here and on Lucee 7.1 / 8.0, `UnaryExpression` on 7.0) became the contract word
`ast-update-expression-node` (3.7, word fourteen), emitted. `ast-header-attributes-partial` stays proposed by us and is not
emitted (deferred by the contract owner).

## Per-request coverage

"What did *this* request (this spec, this bundle) run?" Both ways in of the contract (section 10.6) exist; the calls are on
`createObject( "java", "io.github.xdecock.luceecoverage.Coverage" )` and on the analysis component (`luceecoverage.Coverage`).

```cfml
cov = createObject( "component", "luceecoverage.Coverage" ).init();   // the recording itself: rec.start()
cov.beginRequest( "bundle-17" );          // on the thread of the request: what it runs from now on is counted for it
try { runTheBundle(); } finally { report = cov.endRequest( "bundle-17" ); }   // = cov.forRequest( "bundle-17" )
report.lines( path ); report.branches( path ); report.partialLines( path ); report.getBranchesNotMeasured( path );
cov.lines( path, "bundle-17" );           // the same: the id is the optional last argument of the four per-file calls
cov.releaseRequest( "bundle-17" );        // frees the report

cov.perRequestAuto( true );               // every request of the server (or the CLI run) is a request: "auto-12"
id = cov.currentRequest();                // "" outside a request
```

| Call | Answer |
|---|---|
| `beginRequest( id )` | opens the request on this thread; an error when the thread is already in one or the id is still running |
| `endRequest( id )` | closes it: its counts are added to the global ones (once) and its report is kept. The CFC returns `forRequest( id )`; the Java shim answers `false` for an unknown id |
| `releaseRequest( id )` | frees a finished report; idempotent, no-op for an unknown id |
| `forRequest( id )`, `getRequestId()` | a Coverage whose four per-file calls answer for that request |
| `currentRequest()`, `requestIds()`, `requestsRunning()` | the open request of this thread (`""`), the ids held, how many requests and tasks have not ended |
| `perRequestAuto( on )` | each request becomes one on its own, named `auto-<n>`; a `beginRequest` left open (abort, timeout, error) ends with its request |
| `liveGlobalRead( on )` | a global read also adds what the running requests have counted so far (off by default; never high) |

- **The global report is the sum of the requests that have ended** plus what ran outside any request. A global read
  during a running request does not include it (unless `liveGlobalRead( true )`); `requestsRunning()` is 0 when every
  figure is final. `stop()` adds the requests still running once each (their end adds nothing more) and they keep their
  own report; `start()` forgets every report, and a request still running ends into the capture it began in, not the new
  one, except the request that calls `start()`, which begins again, empty, in the new capture.
- **Tasks.** A `cfthread` a request starts while it is open counts for it (join it before reading the report). A task
  that outlives its request (a scheduled task, an executor task) does not.
- **An id that is unknown, released or expired answers as a request that ran nothing** (every executable line at 0), never an
  error; a request that did not run a file lists it at 0 when asked directly.
- **Kept**: at most 256 finished reports (the oldest goes first) and none older than 600 s (`MAX_FINISHED_REQUESTS`,
  `REQUEST_TTL` in `coverage.rs`); running requests are never dropped.
- **Recompile.** A running request keeps its own counters across `recompile( path )` (the sites it recorded against are its
  own); what it folds into the global report later lands on the source positions the global report still knows.
- **Cost.** With coverage off nothing changed. With coverage on and no request open, the hit path adds one relaxed atomic
  load. In a request the counter is the request's own (its own mutex, never contended), found through a thread-local.
  Measurements: see the commit message of the per-request change.

## The engine recorder profile

**`fileHits( path )`** returns `{ offsets: { "<offset>": hits, ... }, lines: { "<line>": hits, ... }, crc32: "<8 lower-case hex>", instrumented: boolean }`. `lines` (contract 6, additive) is the engine's own per-line figure, the same as `lines()` and from the same report as `offsets` (a statement counts on the line of its start offset; `0` for a line that never ran; `{}` when `instrumented` is false); a consumer must not recompute it from `offsets`.
`path` is the file's canonical absolute path (the keys of `lines()` / `branches()`). There is one key per counted
STATEMENT, `0` when it did not run; the key is the statement's START offset, 0-based, in code points (a CODE POINT index, not `mid()`'s unit: `len()` / `mid()` count UTF-16 units, so the two agree except after a
character beyond the BMP, an emoji say, which is one code point and two units; Lucee reports UTF-16 units, hence
`offsetUnit`. A CRLF is two, a leading BOM is none), so a consumer slices the source with
`mid( src, offset + 1, n )` when the text before it has no character beyond the BMP, and converts the offset to a unit index otherwise (`capabilities().offsetUnit` says which unit the keys are in). A tag is one statement at its `<`; the text between tags is one where its first visible
character is; a `<cfscript>` island's statements are where they are in the template. The statements of one start offset
add up (none shares one in the repo corpus: 39,079 statements in 1,612 files, no collision; an `if` is not counted again
for its `else if`, a `for` is one statement and its init is not).

- `crc32` is the CRC-32 of the file's raw bytes (BOM included), the staleness token of `lines()` / `branches()`.
- `instrumented` is `false`, with `offsets: {}`, for a file with nothing to log (an empty file, an interface, a
  component that declares only): not an error. `unmeasuredFiles()` lists those the recorder has seen.
- A path that does not exist, or a file that does not compile, throws `lucee.coverage.page`.
- A **stale** file (changed since it was measured) does not throw: it answers from the current source, compiled for
  analysis (zero counts, never what ran as other source), with its current `crc32`: the consumer compares.
- The hits of every compilation of the file this process made (several, in a serve process that recompiled it) are
  merged, as in `lines()`.

**`condition`** on a decision of `branches()`: `{ from: { line, column, offset }, to: { line, column, offset } }`, line
and column 1-based, offset 0-based in code points (`offsetUnit`), `to` EXCLUSIVE: the extent of the tested expression, with
`mid( src, from.offset + 1, to.offset - from.offset )` equal to it (for a source without characters beyond the BMP; convert to unit indexes otherwise). Grouping parentheses (`if ( ( a ) )`) and the
hashes of `#...#` are outside it. Present on `if` / `else if` (each its own decision), `while`, `for ( ; cond ; )`,
`<cfloop condition=>` and `switch` (the switch expression; a tag's `expression=`); the key is absent where there is no
measurable condition: `catch`, `for ... in`, a counted `<cfloop from= to=>` / `<cfloop array=>` (the test is generated),
and a tag whose test cannot be placed verbatim in the tag (`<cfif #x# gt 1>`, a comment inside it). A script
`do { } while ( c )` is not a decision here, so it has no condition. Tags place their condition by finding its text in
the opening tag (`cfml_compiler::tag_ast::Template::condition`), then taking the extent of the expression, so a
`<cfif ( a )>` is `a`.

**`recompile( path | array )`** drops what the recorder holds for a file (the counts AND the registered sites of every
compilation of it: the slots stay, empty, because compiled code still running carries their ids, and a late hit finds
nothing and counts nothing) and makes the NEXT load read the file from disk. It returns the number of files that had
anything to drop (a recorded compilation or a cached bytecode program); an unknown path is `0`, a path given twice (or
through two spellings of one file) counts once. The next load is guaranteed fresh because it drops, by path and by
canonical identity: this request's freshness memo and canonical-path memos, and the shared **bytecode cache** entry,
whatever the spelling that keyed it. That cache checks the file's mtime in dev (a same-second rewrite of the same
length passes it) and trusts its entries without looking in `--production`: both are covered. Other production
caches hold no content: `component_path_cache`, `canonicalize_cache`, `exists_cache` map names to paths, and the
class and static-scope caches are keyed by the compiled program's identity (a recompile is a new one). Tests:
`crates/cli/tests/coverage_recompile.rs` (dev and `--production`, rewriting at the same length and the same mtime) and
`tests/stdlib/test_coverage_provider.cfm`.

## What is not measured

- A script `do { } while ( ... )` is not a decision (lucee-coverage reports it as a `loop` with `reached: -1`).
- There is no per-request coverage.
- `getBranchesNotMeasured()` lists only `compile-error` and `stale-source`: this recorder never withholds a decision it has a site for,
  and there is no uninstrumented page in a configured process, so the other reasons (`jump-count-mismatch`,
  `string-expression`, `analysis-failed`, `not-instrumented`, `pseudo-constructor`) do not occur. A `<cfloop condition="a and b">` is a loop like any other, its `and` being text.
- `partialLines( path )` lists a line when two or more statements START on it and some ran and some never did (a
  one-line closure that was not called, an `if` / `else`, `try` / `catch`, `switch`, a loop body or a
  `<cfif>x<cfelse>y</cfif>` with an arm that did not run, a statement after one that threw). It gives no position, never
  lists a line with a single statement, and says nothing of the parts of an expression. `[]` for a file that does not
  compile, does not exist, or changed since it was measured (CRC-32). Expression-bodied arrows (`x => x * 2`) count their
  body as a statement, as Lucee does.
- A file changed since it was measured (contract 10.8 P1): `branches()` and `partialLines()` are `[]`, `lines()` throws
  `lucee.coverage.page`, `getBranchesNotMeasured()` lists it as `[ { line: 1, reason: "stale-source" } ]` (line 1 stands for
  the file), and `fileHits()` never throws (current compile's offsets and `crc32`).
- `capabilities().quirks` is `default-arguments-unlogged`, `do-while-not-a-decision`, `import-unlogged` (informational words of 10.7).
