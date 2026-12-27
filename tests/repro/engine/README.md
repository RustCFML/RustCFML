# Engine-difference repros (RustCFML vs Lucee)

> **Promoted.** The four scenario files below were fixed in the engine and moved into the
> registered suite: s1 -> `tests/oop/test_extends_variables_fn_same_name.cfm`,
> s2 -> `tests/tags/test_tag_var_keyword_identifiers.cfm`,
> s3 -> `tests/tags/test_cfexecute_nonzero_exit.cfm`, s4 -> `tests/stdlib/test_pagepoolclear.cfm`
> (fixtures next to them). Only `s2_keyword_probe.cfm` (informational, self-contained) remains here. The text below is the historical analysis.

## (historical) unregistered, red on RustCFML by design

Synthetic tests for four differences found by a downstream consumer (RustCFML build
`89acaa42`). Each file passes on the pinned Lucee (`7.1.2.191`, `server.json`) and is red on
RustCFML today; that pair is the proof. **They are deliberately NOT in `tests/runner.cfm`**,
so they cannot break the release gate. They are *tests only*: no engine change.

Each file is standalone and prints one line per check, `ok <label>` or
`FAIL <label> | got: ... | expected: ...` (plus a few `info` lines), then `SUMMARY passed/total`.

```bash
cd tests/repro/engine
rustcfml s1_extends_fn_var_same_name.cfm                    # RustCFML
box server start                                            # Lucee (pinned by server.json), then:
curl -s http://127.0.0.1:8599/tests/repro/engine/s1_extends_fn_var_same_name.cfm
```

| file | Lucee 7.1.2.191 | RustCFML @ 89acaa42 |
|---|---|---|
| `s1_extends_fn_var_same_name.cfm` | SUMMARY 12/12 | SUMMARY 5/12 |
| `s2_tag_var_identifiers.cfm` | SUMMARY 677/677 | SUMMARY 490/677 |
| `s3_cfexecute_nonzero_exit.cfm` | SUMMARY 74/74 | SUMMARY 24/74 |
| `s4_pagepoolclear.cfm` | SUMMARY 10/10 | SUMMARY 4/10 |

Helper components/templates live in `fixtures/` (`s1/`, `PkgA.cfc`, `s2/`, `s2ctl/`, `s3/`).
Files generated at run time (`fixtures/s2gen/`, `fixtures/s4tmp/`) are deleted by the test.
`s2_keyword_probe.cfm` is an *informational* probe (prints the table below, asserts nothing).

> **Golden bytecode test:** `crates/cfml-vm/tests/tag_ast_golden.rs` walks every template
> under `tests/` and fails on new ones. These `.cfm`/`.cfc` files (all under
> `tests/repro/engine/`) need rows in `crates/cfml-vm/tests/fixtures/tag_ast_golden.txt`
> before the branch is merged; they were not added here (no build was done).
> Note the generated `s2gen`/`s4tmp` files do not exist at rest, so need no rows.

---

## Scenario 1 — `extends` + variables-scope assignment named like a function

Verified on Lucee: **A (extends Base) works exactly like B** — `new A().flags()` returns
`["a","b"]` (no difference between with/without parent). So the consumer's failure is
RustCFML-only. Lucee results for every variant (all asserted):

| variant | Lucee | RustCFML today |
|---|---|---|
| B: no extends, `variables.FLAGS` + `flags()` | `["a","b"]` | same (ok) |
| A: `extends="Base"` | `["a","b"]` | **FAIL**: `The function [flags] has an invalid return value , [Cannot cast Object type [user defined function (flags)] to a value of type [array]]` |
| grandparent (`GrandChild extends Mid extends Base`) | `["a","b"]` | **FAIL** same message |
| `extends="s1.Base"` (package path, `fixtures/PkgA.cfc`) | `["a","b"]` | **FAIL** same message |
| function declared BEFORE the assignment, no extends | `["a","b"]` | ok |
| function declared BEFORE the assignment, extends | `["a","b"]` | **FAIL** same message |
| parent's pseudo-ctor assigns `variables.FLAGS`, child owns `flags()` | **throws** `...has an invalid return value...` (same as RustCFML's A) | same exception (ok) |
| `this.FLAGS = [...]` + `flags()` (no extends / extends) | **throws** `Member [flags] of component [...] is not a function` (`this.FLAGS` REPLACES the function) | **FAIL**: returns `["a","b"]` (function still callable) |
| private `flags()` + `variables.FLAGS`, no extends | **throws** `No matching function [FLAGS] found` (the assignment replaces the private function) | same exception (ok) |
| private `flags()` + `variables.FLAGS`, extends | **throws** `No matching function [FLAGS] found` | **FAIL**: throws the invalid-return-value error instead |
| control: different names (`FLAGZ`) with extends | `["a","b"]` | ok |

RustCFML red lines (7): `A`, `GrandChild`, `PkgA`, `ThisB`, `ThisA`, `FnBeforeA`, `PrivA`.

Notes: on Lucee a function and a same-named variable collide in the same scope, so the shapes
where the assignment *replaces* the function (`this.FLAGS`, private function, parent assigns while
the child owns the function) throw there too and are asserted as exceptions. The benign shape
(public function + `variables.FLAGS` in the same component, with or without `extends`) works on
Lucee; the RustCFML bug is that with a parent, `variables.FLAGS` resolves to the function
instead of the array (also for a function declared before the assignment, 2-level parents and
package-path `extends`).

**Promote:** the files print their own `ok/FAIL`/`SUMMARY`; to register, convert `chk()` to the
harness (`suiteBegin`/`assert`/`suiteEnd`, no own `SUMMARY`), add the
`<cf_runtest file="repro/engine/s1_extends_fn_var_same_name.cfm">` line, and add golden rows.
(Same recipe for the other three files below.)

---

## Scenario 2 — `var` in tag components, keyword-named variables

**Surprise: it is not about keywords.** Execution of the consumer's component works on RustCFML
(`new T().f()` returns `{}`); the failure is `astFromPath()`, and it fails for **any**
`<cfset var NAME = ...>` in a tag-component function, including `zzz`:
`Unexpected Identifier("zzz") after expression`. Lucee parses all of them.
`<cfset NAME = ...>` (no `var`), `<cfset local.NAME = ...>`, `<cfscript>var NAME...</cfscript>`
and `<cfargument name="header">` (with a bare reference) parse fine on both. Part C of the test pins
this with the control name `zzz`.

Separately, a handful of keywords genuinely fail at **execution** time on RustCFML (Lucee accepts
all of them as variable names; see table): `include throw lock savecontent import interface new
switch try return break continue function var if for while do rethrow` (all forms) and `cookie`
(tag `var` form only).

Lucee verified: accepts every word below as a variable name in tag `<cfset var W>` (T), tag
`<cfset W>` (N), script `var W` (S), script `W =` (SN) and parses them via `astFromPath` (A*),
except: `not` (rejected everywhere), `return` (rejected in S/SN), `try` and `do` (rejected in SN).
No assertions are made for those cells.

Columns: `T`/`N`/`S`/`SN` = execution (`new X().f()`), `AT`/`AN`/`AS`/`ASN` = `astFromPath`
of the same generated file. The table lists the cells where the engine fails.
(RustCFML additionally *accepts* `not`, which Lucee rejects — not asserted.)

| word | Lucee 7.1.2.191 rejects (cells) | RustCFML rejects (cells) |
|---|---|---|
| `header` | none | AT |
| `location` | none | AT |
| `abort` | none | AT |
| `exit` | none | AT |
| `include` | none | T,N,S,SN,AT |
| `param` | none | AT |
| `throw` | none | T,N,S,SN,AT |
| `thread` | none | AT |
| `lock` | none | T,N,S,SN,AT,AS,ASN |
| `loop` | none | AT |
| `transaction` | none | AT |
| `setting` | none | AT |
| `content` | none | AT |
| `cookie` | none | T,AT |
| `flush` | none | AT |
| `dump` | none | AT |
| `log` | none | AT |
| `mail` | none | AT |
| `query` | none | AT |
| `savecontent` | none | T,N,S,SN,AT,AS,ASN |
| `silent` | none | AT |
| `file` | none | AT |
| `directory` | none | AT |
| `schedule` | none | AT |
| `wddx` | none | AT |
| `zip` | none | AT |
| `import` | none | T,N,S,SN,AT,AS,ASN |
| `property` | none | AT |
| `static` | none | AT |
| `final` | none | AT |
| `abstract` | none | AT |
| `interface` | none | T,N,S,SN,AT,AS,ASN |
| `new` | none | T,N,S,SN,AT,AN |
| `default` | none | AT |
| `case` | none | AT |
| `switch` | none | T,N,S,SN,AT,AS,ASN |
| `try` | SN,ASN | T,N,S,SN,AT,AS,ASN |
| `catch` | none | AT |
| `finally` | none | AT |
| `return` | S,SN,AS,ASN | T,N,S,SN,AT |
| `break` | none | T,N,S,SN,AT |
| `continue` | none | T,N,S,SN,AT |
| `function` | none | T,N,S,SN,AT,AN,AS,ASN |
| `var` | none | T,N,S,SN,AT,AS,ASN |
| `in` | none | AT |
| `is` | none | AT |
| `eq` | none | AT |
| `mod` | none | AT |
| `and` | none | AT |
| `or` | none | AT |
| `not` | T,N,S,SN,AT,AN,AS,ASN | AT,AN |
| `if` | none | T,N,S,SN,AT,AS,ASN |
| `else` | none | AT |
| `for` | none | T,N,S,SN,AT,AS,ASN |
| `while` | none | T,N,S,SN,AT,AS,ASN |
| `do` | SN,ASN | T,N,S,SN,AT,AS,ASN |
| `component` | none | AT |
| `java` | none | AT |
| `private` | none | AT |
| `public` | none | AT |
| `remote` | none | AT |
| `package` | none | AT |
| `rethrow` | none | T,N,S,SN,AT |
| `pageencoding` | none | AT |
| `output` | none | AT |
| `xml` | none | AT |
| `http` | none | AT |
| `ftp` | none | AT |
| `invoke` | none | AT |
| `object` | none | AT |
| `execute` | none | AT |
| `trace` | none | AT |
| `timer` | none | AT |
| `dbinfo` | none | AT |
| `application` | none | AT |
| `assert` | none | AT |
| `echo` | none | AT |
| `sleep` | none | AT |
| `storedproc` | none | AT |
| `htmlhead` | none | AT |
| `url` | none | AT |
| `form` | none | AT |
| `session` | none | AT |
| `request` | none | AT |

**Promote:** after the fix, register `s2_tag_var_identifiers.cfm` (and add golden rows for it and
`fixtures/s2/*`, `fixtures/s2ctl/*`).

---

## Scenario 3 — `cfexecute` with a failing process

What the consumer assumed ("Lucee throws or returns the text") is only half true. **Lucee
7.1.2.191 (verified, script and tag form identical):**

| process | Lucee |
|---|---|
| exit ≠ 0 **and** stderr non-empty (`sh -c 'echo out; echo err 1>&2; exit 3'`, `git -C /tmp status` (128), `ls /nonexistent`) | **throws** `type="application"`, `message="Error invoking external process"`, `detail="lucee.commons.cli.CommandException: <stderr text>"` (e.g. `...: err\n`, `...: fatal: not a git repository ...`). `variable` = `""` (stdout is discarded), and this is the same **with** `errorVariable` — which is then `""` (empty, *not* the stderr text). The stderr text is only in the exception `detail`. |
| exit ≠ 0, stdout only (`echo out; exit 3`) or no output (`exit 3`, `false`) | **no exception**, `variable` = stdout (`"out\n"` or `""`) |
| exit 0 + stderr, no `errorVariable` | no exception, `variable` = stdout |
| exit 0 + stderr, `errorVariable` set | no exception, `variable`=`"out\n"`, `errorVariable`=`"err\n"` |
| command cannot start (`/no/such/command_xyz`) | throws same type/message; `detail="java.io.IOException: Cannot run program \"/no/such/command_xyz\": error=2, No such file or directory"` |
| `timeout=1` on `sleep 5` (with or without `terminateOnTimeout`) | throws `application`, message `timeout [1000 ms] expired while executing [sleep 5]` |

Lucee ignores the exit code by itself: the trigger is *non-zero exit with stderr output*.

RustCFML today: never throws on a non-zero exit (git case: `o` = `""`, no exception; sh case
returns stdout `"out\n"` and `errorVariable`=`"err\n"`), ignores `timeout` (no exception), and for a
missing command throws `Error invoking external process: failed to spawn '...': No such file or
directory (os error 2)` (different message, empty detail). 24/74 pass: all the red lines are
the throw/type/message/detail/variable checks for those shapes, in both script and tag forms
(`FAIL script: git status outside a repo (exit 128): throws | got: false | expected: true` etc.).
The "no exception" rows already agree and stay green.

Skips with `SKIP ...` + `SUMMARY 0/0` if `sh`/`git` are missing. Needs GNU-style `ls`/`sleep`.
The timeout rows make RustCFML wait for the full `sleep 5` (~20 s for the run).

**Promote:** register `s3_cfexecute_nonzero_exit.cfm` (+ golden rows for it and `fixtures/s3/exec_tag.cfm`).
Check the `detail` wording only loosely if RustCFML cannot reproduce the Java class prefix: the
test already asserts only *contains* for `detail` and exact text for `message`.

---

## Scenario 4 — `pagePoolClear()`

Lucee 7.1.2.191: `pagePoolClear()` returns `true`. **Surprise:** with the default
(`inspectTemplate=auto`, internal value 8) Lucee serves the rewritten content even *without*
`pagePoolClear()`, even when size and mtime are identical (pinned with `touch -d`): both
`include` and `new` returned `v2` before the clear (printed as `info` lines). The
`inspectTemplate="never"` variant could not be verified: in 7.1.2.191 `this.inspectTemplate` in
Application.cfc is not a recognised setting (it only appears as an unrecognised key in
`getApplicationSettings()`), `application action="update" inspectTemplate=...` is accepted but
ignored, application `this.mappings` entries have no inspect option (the mapping's
`getInspectTemplate()` stays 8), and the server-level setting needs the admin password. So the
asserted contract is the part Lucee guarantees: *after* `pagePoolClear()` the rewritten source runs.

RustCFML: `No matching function [PAGEPOOLCLEAR] found`; and (CLI mode) the old content (`v1`) is
served after a same-length same-mtime rewrite, for include, `new`, and `createObject`. 4/10 pass
(the pre-rewrite loads); the red lines are `pagePoolClear() returns true` and the five
"serves vN after pagePoolClear" checks.

Needs the `touch` binary (else `SKIP` / `SUMMARY 0/0`).

**Promote:** implement `pagePoolClear()` (returns `true`), register
`s4_pagepoolclear.cfm` (+ golden rows for it).
