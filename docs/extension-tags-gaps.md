# Extension-provided tags (GH #560): what was missing for full support

Proof of concept on `poc/extension-tags`, built on `feat/tag-ast-coverage`. The
PoC fixture and expectations are `crates/cfml-vm/tests/foreign_tags_poc.rs`
(47 tests: every syntax, nesting, write-back, policy, coverage, cache). No test is ignored any more; what is left open is listed below.

Verdict: the mechanism shipped in v0.757.0 is sound and covers the issue's list.
What was missing is around its edges, mostly **names the engine does not know in
advance**, **policy**, and **diagnostics**.

## What already works (verified by test, on the native tag front-end)

`<cfX>`, `x a=1;`, `x a=1 { }` and `cfX( a=1 ) { }` for the engine's known tag
names; mixed-case names and attributes; XML self-closing; `include`; script CFCs
and tag CFCs; tag islands in script; `cfoutput`/`cfsavecontent` wrapping;
`cfbreak` and `cfexit` inside a body (capture restored); three-level
nesting through a result; `attributeCollection` merge (explicit attributes
win); `#expr#` interpolation; write-back of `name`/`result`/`variable` into
`local.`, `variables.`, `arguments.`, `request.`; `getBaseTag*` unaffected;
two extensions declaring one tag (case-insensitive) refused at load
(`extensions.rs` tests); child threads re-register extensions
(`register_vm_runtime` -> `apply_native_modules`).

## Fixed in the PoC

| # | Gap | Fix | Test |
|---|-----|-----|------|
| GAP-1 | **Tags outside the engine's known list had no script forms.** `gauge value="7";` parsed as a bare name plus assignments (silent no-op) and `cfgauge(value="7")` was "No matching function". Only `<cfgauge>` worked. | `cfml_compiler::ext_tags`: a process-wide set of declared tag names, filled when an extension is adopted; the parser consults it for the statement, block and function forms. | `u1`-`u3`, `a5` |
| GAP-2 | Compiled code now depends on which extensions are loaded (GAP-1), so the disk bytecode cache could serve a script compiled before the extension was installed. | `ext_tags::digest()` is folded into the disk cache key (zero when none declared, so existing keys are unchanged). | `p2` |
| GAP-3 | Extension tags went through the old text lowering, so a body was lowered as text. | Done on the porting branch (`f40f9bae`, `tag_ast/native.rs::extension_tag`): `__cftag_start`, the body in place, `__cftag_end()`. This PoC was rebased onto it and dropped its own copy; `c1` and the differential test cover it. | `c1`, `tag_ast_diff` |
| GAP-4 | Refusal with no extension said only "not implemented"; the issue asks for an install hint. | For names on the engine's known-unimplemented list the message ends with the `rustcfml ext install` hint. Unknown names get no hint (we cannot know who provides them). | `r1`, `foreign_tags::a_tag_no_extension_provides_still_refuses` |
| GAP-5 | **`security.disallowedFunctions` did not apply to extension tags** (the tag is not a function call, so the name gate never saw it). | `ext_tag_start` refuses when `cfX` or `X` is disallowed. | `p1` |
| GAP-6 | A child's record had no `children`, so a nested family (`chart` > `chartseries` > `chartdata`) was unreachable unless every intermediate handler re-exported its children as `result`. | The child record carries the children it collected itself. | `n1` |
| GAP-11 | `rustcfml ext list` showed counts only. | It names the tags each loaded extension provides. | (cli, manual) |

## Fixed afterwards

| # | Gap | Fix | Test |
|---|-----|-----|------|
| GAP-7 | Write-back accepted dotted paths only: `name="a[2]"` / `name="s['k']"` was stored under that literal text, and an array root was replaced by a struct. Shared with `cfquery name=`. | `target_path.rs` parses `a[2]`, `s['k']`, `s.list[1].name` and assigns through structs and arrays in place (creating structs, growing arrays); `store_runtime_path` uses it when the target holds a bracket. A target that cannot be followed is an error, and the `Call` arm now routes a write-back error through the enclosing `try` instead of returning past it. | `w3`-`w6`, unit tests in `target_path.rs` |
| GAP-8 | `tagContext` frames carried `template`/`line` only. | `StackFrame` gains `tag`, set on the innermost frame when an extension tag's start or end fails; `tagContext` emits it (`tag: "cfpdfparam"`). Every frame now also has Lucee's `type`, `codePrintPlain` and `codePrintHTML`, and a template entered by `cfinclude`/`cfmodule`/a custom tag is followed by its call site, as in Lucee (probed on 7.1.2.191). | `r3`-`r7`, `tests/core/test_tagcontext_frames.cfm` |
| GAP-9 | `getBaseTagList()` / `getBaseTagData()` did not see open extension tags. | `ext_tag_start` pushes a `base_tag_stack` entry (`CF<NAME>`, `attributes`, `thistag`) that the existing unwinding drops. Built-in tags are still not listed. | `i1`, `i4`-`i6` |
| GAP-10 | `astFromString` could not say that an extension provides a tag. | Decided: `isBuiltIn` stays `true` for every `cf` tag (Lucee parity); the node gets `extension` naming the providing module. `ext_tags::register` now records the module. | `i2`, `i3`, `i7` |

## Built-in tags in `getBaseTagList()`

Probed on Lucee 7.1.2.191 (an own instance; every assertion in
`tests/tags/test_getbasetaglist_builtin_tags.cfm` passes on both engines).
Lucee walks the page context's current-tag chain, so it lists a built-in tag
while its body runs when the tag is a runtime object, and never lists the tags
it compiles inline.

| Listed (Lucee) | Here |
|---|---|
| `CFSAVECONTENT`, `CFSILENT` (tag and script form) | listed |
| `CFLOCK`, `CFTRANSACTION` (tag and script form) | listed (`__cflock_start`/`_end`, `__cftransaction_start`/`_end`) |
| `CFQUERY` (body of a dynamic query), `CFMAIL`, `CFMAILPART` | listed |
| `CFPROCESSINGDIRECTIVE` | listed when `suppressWhitespace` is on (the only form that captures) |
| `CFMODULE`, `CF_NAME`, extension tags | listed (earlier work) |
| `CFTIMER`, `CFXML`, `CFCACHE` | not implemented as body tags here |
| child tags while their attributes are evaluated: `CFHTTPPARAM,CFHTTP`, `CFQUERYPARAM,CFQUERY`, `CFINVOKEARGUMENT,CFINVOKE`, `CFMAILPART,CFMAIL` | not listed: the engine evaluates these attributes as arguments of the parent call, outside any entry |
| a static `cfquery` body (`#expr#` becomes a bind parameter) | not listed, same reason |

Never listed, on Lucee and here: `cfoutput`, every `cfloop` form, `cfif`,
`cfswitch`, `cftry`/`cfcatch`/`cffinally`, `cfscript`, `for`, a `cffunction`
body. A `cfthread` body starts with an empty list, even inside a
`<cfsavecontent>`.

The list belongs to the request, not to the function: a CFC method called
inside `<cflock>` and a `<cfinclude>` inside `<cfsavecontent>` both see the
entry. A throw out of a body, or a `return` out of a function holding one,
leaves nothing listed.

`getBaseTagData()` finds only custom-tag (`CFTag`) ancestors on Lucee, so it
throws `can't find base tag with name [cflock]` for a built-in tag, and it does
here. (An extension tag here does return its data: Lucee's own extension tags
are Java objects that cannot be found either, so this is a deliberate superset.)

Not copied from Lucee: a `<cfbreak>` out of a `<cftransaction>` leaves
`CFTRANSACTION` listed for the rest of the request there, a leak. Here the
`finally` that ends the block removes it.

A `break` or `continue` out of a `<cflock>`, `<cftransaction>` or output-capture
body (`<cfsavecontent>`, `<cfsilent>`, a query or mail body) closes it: a lock or
transaction by its `finally`, a capture by the `AbandonCapture` op that codegen
emits for the jump, which discards the buffer and the capture's entry here.

## Still open

* **`tagContext` differences from Lucee.** `id` is `CFML` where Lucee has `??`, and
  `raw_trace` has its own format (see `docs/lucee-differences.md`). Lucee does not
  name custom tags or `cfmodule` in `tagContext` (no `tag` key): the frames are the
  tag's template and its call site, which is what is emitted. The excerpt keys are
  omitted when a template cannot be read; Lucee's behaviour there was inferred.
* **Write-back error timing.** Only the plain `Call` arm hands a write-back error
  to the enclosing `try`. The other call arms (method calls, named-argument
  calls) still return it past the handler, as they always did for dotted targets.
* **Built-in tags in `getBaseTagList()`**: see the next section for what is
  listed and the few forms that are not.

## Open: decisions needed

* **GAP-12 sandbox mode.** `sandbox` refuses file/network BIFs by name. An
  extension tag (`cfpdf destination=`) or BIF is native code and is not policed
  by that gate at all (foreign BIFs take the fast path before the policy check;
  tags are not calls). Options: refuse every extension tag/BIF in sandbox mode;
  or let the manifest declare `sandbox_safe`. The first is the safe default.
  `disallowedFunctions` is now covered for tags (GAP-5) but **not verified for
  extension BIFs** — worth a test.
* **GAP-13 known-name list vs. declared set.** `UNSUPPORTED_TAG_STATEMENTS` still
  exists (so the script forms work with no extension loaded and refuse with the
  right error). Long term it could shrink to the names Lucee/ACF define; the
  declared set already covers everything an extension adds.
* **GAP-14 body as closure vs inline.** The issue proposed a closure; the shipped
  design runs the body inline in the caller (so `break`/`return`/`local`/`catch`
  behave as anywhere). That is better for correctness; the only loss is a
  handler that wants to run the body *several times* or *not at all after
  looking at its attributes* (it can already skip it: the body has run before
  the handler is called). Document the limitation rather than change.

## Not testable in-process / not done

* `cfthread` bodies: the in-process test VM has no thread spawner (the plain
  `cfthread`/`join` also fails there), so extension tags inside a thread were
  checked by reading: child VMs call `register_vm_runtime` ->
  `apply_native_modules`, which registers every loaded extension. Needs a CLI
  test with a built `.rcx`.
* Hot reload: extensions are loaded once at startup; installing one needs a
  restart (documented). With GAP-2 a restarted server does not serve stale
  bytecode. A dev-mode in-memory cache is per process, so it cannot go stale.
* wasm / cfml-worker: no extension loading there (`LOADED_EXTENSIONS` is
  `cfg(not(wasm32))`); the new registry is plain `std::sync` and builds on both.
  Verified by the wasm32 build in the gate below.
* Real Preside/Wheels/TestBox A/B (the issue's gate): not run here.
