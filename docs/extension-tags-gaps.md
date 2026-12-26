# Extension-provided tags (GH #560): what was missing for full support

Proof of concept on `poc/extension-tags`, built on `feat/tag-ast-coverage`. The
PoC fixture and expectations are `crates/cfml-vm/tests/foreign_tags_poc.rs`
(35 tests: every syntax, nesting, write-back, policy, coverage, cache). Tests
marked `#[ignore = "GAP-n: ..."]` are the gaps still open.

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

## Open: small, clear (not done here)

| # | Gap | Evidence | Proposed fix | Effort |
|---|-----|----------|--------------|--------|
| GAP-7 | Write-back accepts dotted paths only. `name="a[2]"` / `name="s['k']"` is silently not assigned. The channel (`pending_result_writeback` -> `store_runtime_path`) is shared with `cfquery name=`, so both have it. | `w3` (ignored) | Teach `store_runtime_path` bracket segments. | S |
| GAP-8 | `tagContext` frames carry `template`/`line` only: no tag name, no `type`, no code print. Not specific to extensions, but the issue asks for the tag name. | `r3` (ignored); `r2` passes (template, line) | `StackFrame` gains an optional tag name set by `__cftag_start`/custom tags; emit `tag` + Lucee's `type` and `codePrintPlain`. | M |
| GAP-9 | `getBaseTagList()` / `getBaseTagData()` do not see open extension tags (documented). | `i1` (ignored) | Decide first: Lucee lists only custom tags. If extension tags should appear, push onto `base_tag_stack` in `ext_tag_start`. | S |

## Open: decisions needed

* **GAP-10 `astFromString` `isBuiltIn`.** Every `cf`-prefixed tag is `isBuiltIn:true`,
  including `<cfpdf>` that this engine delegates to an extension. Lucee's PDF is
  also extension-provided yet `isBuiltIn:true` there; probably leave, but it is
  an observable. (`i2`, ignored.)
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
