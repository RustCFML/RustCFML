//! Tags provided by `.rcx` extensions (GH #560).
//!
//! Every CFML tag the engine does not implement itself — `<cfpdf>`, its
//! statement form `pdf action="…";`, its block form `document … { … }` — lowers
//! the same way whatever is loaded:
//!
//! ```text
//! __cftag_start( "pdf", { action: "merge", … }, true );
//! …body…
//! __cftag_end();
//! ```
//!
//! so compiled bytecode never depends on the extension set, and the tag is
//! resolved here at run time. With no extension providing it, `__cftag_start`
//! refuses exactly as the old lowering did.
//!
//! The body runs INLINE, in the caller's frame, between the two calls — not as
//! a closure — so `cfbreak`, `cfreturn` and `local` writes inside it mean what
//! they mean anywhere else. The pair rides the custom-tag machinery for that:
//! each start pushes one `custom_tag_stack` entry and one capture buffer, so
//! the existing unwinding (`AbandonTagPairs` for break/continue, the frame-exit
//! backstop for return/abort, the try handler's depths for a throw) already
//! drops an abandoned extension tag correctly.
//!
//! A tag may declare a START hook, run by `__cftag_start` before the body in
//! the caller's frame (`<cfdocumentitem>` sets `cfdocument` there for the body
//! to read). Its handler, run by `__cftag_end`, may ask for the body to run
//! again (`ctx.repeat_body()`): the tag is re-armed exactly as a custom tag's
//! `<cfexit method="loop">` re-arms, and the `TagLoopBack` codegen emits after
//! every `__cftag_end()` rewinds to the body.

use super::*;

/// The handler call in progress, for `ctx.repeat_body()` and `ctx.body_pass()`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ExtTagCall {
    /// Which pass of the body just ended, from 1.
    pub(crate) pass: u32,
    /// Written with a body: only such a tag can repeat it.
    pub(crate) has_body: bool,
    /// The handler asked for another pass.
    pub(crate) repeat: bool,
}

/// Names this module handles. Every one returns — there is no fall-through.
#[inline]
pub(crate) fn handles(name_lower: &str) -> bool {
    matches!(name_lower, "__cftag_start" | "__cftag_end")
}

/// One extension tag between its start and end.
#[derive(Clone)]
pub(crate) struct ExtTagRun {
    pub(crate) tag: foreign::ForeignTag,
    /// Written with a body (an end tag, or a `{ … }` block).
    has_body: bool,
    /// `saved_output_buffers.len()` once this tag's capture buffer was pushed:
    /// the buffer is current while the stack is exactly this deep, and sits at
    /// this index once something nested pushes over it.
    body_depth: usize,
    /// For a child tag: the `custom_tag_stack` index of the parent it records
    /// itself on, and how many characters of the parent's body had been
    /// generated when it started.
    parent: Option<(usize, usize)>,
    /// Child records of the current pass, in execution order.
    children: Vec<CfmlValue>,
    /// Which pass of the body this is, from 1 (see `ctx.repeat_body()`).
    pass: u32,
}

impl CfmlVirtualMachine {
    pub(crate) fn dispatch_ext_tag(
        &mut self,
        name_lower: &str,
        args: Vec<CfmlValue>,
        parent_locals: &ValueMap,
    ) -> CfmlResult {
        // The tag a failure belongs to, for `tagContext`: named by the start
        // call's first argument, and by the open run for the end call.
        let tag = match name_lower {
            "__cftag_start" => args.first().map(|v| v.as_string().to_lowercase()),
            "__cftag_end" => self
                .custom_tag_stack
                .last()
                .and_then(|s| s.ext_tag.as_ref())
                .map(|run| run.tag.name.to_lowercase()),
            _ => None,
        };
        let result = match name_lower {
            "__cftag_start" => self.ext_tag_start(args, parent_locals),
            "__cftag_end" => self.ext_tag_end(parent_locals),
            _ => return Err(intercepts_common::unhandled()),
        };
        result.map_err(|e| self.name_tag_in_frame(e, tag))
    }

    /// Record on the innermost frame of an error that the extension tag `tag`
    /// was running, so `tagContext[1].tag` names it. The frames are captured
    /// here, at the throw site, which is also where the line is right.
    fn name_tag_in_frame(&self, mut e: CfmlError, tag: Option<String>) -> CfmlError {
        let Some(tag) = tag else { return e };
        if e.stack_trace.is_empty() {
            e.stack_trace = self.build_stack_trace();
        }
        if let Some(frame) = e.stack_trace.first_mut() {
            if frame.tag.is_none() {
                frame.tag = Some(format!("cf{tag}"));
            }
        }
        e
    }

    fn ext_tag_start(&mut self, args: Vec<CfmlValue>, parent_locals: &ValueMap) -> CfmlResult {
        let mut args = args.into_iter();
        let name = args.next().map(|v| v.as_string().to_lowercase()).unwrap_or_default();
        let attributes = Self::merge_attribute_collection(
            args.next().unwrap_or_else(|| CfmlValue::strukt(ValueMap::default())),
        );
        let has_body = args.next().map(|v| v.is_true()).unwrap_or(false);

        let Some(tag) = self.foreign_tags.get(name.as_str()).copied() else {
            let hint = if cfml_compiler::parser::is_known_extension_tag(&name) {
                " It is a tag an extension provides: install one with `rustcfml ext install <file.rcx>`."
            } else {
                ""
            };
            return Err(CfmlError::runtime(format!(
                "Tag <cf{}> is not implemented, and no loaded extension provides it.{}",
                name, hint
            )));
        };
        // An extension tag is policed by name like any function: disallowing
        // `cfpdf` (or `pdf`) refuses it.
        if let Some(e) = self
            .disallowed_refusal(&format!("cf{name}"))
            .or_else(|| self.disallowed_refusal(&name))
        {
            return Err(e);
        }
        if let Some(e) = self.extension_sandbox_refusal(tag.module) {
            return Err(e);
        }
        match (tag.body, has_body) {
            (foreign::TagBody::None, true) => {
                return Err(CfmlError::runtime(format!(
                    "Tag <cf{}> does not take a body (provided by extension [{}]).",
                    name, tag.module
                )))
            }
            (foreign::TagBody::Required, false) => {
                return Err(CfmlError::runtime(format!(
                    "Tag <cf{}> requires a body: write it with an end tag </cf{}> \
                     (provided by extension [{}]).",
                    name, name, tag.module
                )))
            }
            _ => {}
        }

        // A child records itself on the NEAREST open tag of its declared parent
        // name — not necessarily the innermost tag, so `<cfpdfparam>` inside a
        // `<cfif>` or a `<cf_custom>` within `<cfpdf>` still finds it.
        let parent = match tag.parent {
            None => None,
            Some(parent_name) => {
                let found = self.custom_tag_stack.iter().enumerate().rev().find_map(|(i, s)| {
                    s.ext_tag
                        .as_ref()
                        .filter(|run| run.tag.name == parent_name)
                        .map(|run| (i, run.body_depth))
                });
                let Some((index, parent_depth)) = found else {
                    return Err(CfmlError::runtime(format!(
                        "Tag <cf{}> must be nested inside <cf{}>.",
                        name, parent_name
                    )));
                };
                let parent_body: &str = if self.saved_output_buffers.len() > parent_depth {
                    &self.saved_output_buffers[parent_depth]
                } else {
                    &self.output_buffer
                };
                Some((index, parent_body.chars().count()))
            }
        };

        // The start hook runs in the caller's frame before anything is pushed,
        // so an error from it leaves no half-open tag behind, and anything it
        // writes lands where the tag stands, ahead of the body.
        if let Some(start) = tag.start {
            let _vm = foreign::VmScope::new(self, Some(parent_locals));
            start.call(vec![attributes.clone()])?;
        }

        self.saved_output_buffers.push(std::mem::take(&mut self.output_buffer));
        let body_depth = self.saved_output_buffers.len();
        // The tag is an ancestor of everything in its body, so
        // `getBaseTagList()` / `getBaseTagData()` see it there. It is listed as
        // Lucee lists a built-in tag, `CF<NAME>`; the unwinding that drops an
        // abandoned tag restores `base_tag_stack` to `base_tag_depth`.
        let base_tag_depth = self.base_tag_stack.len();
        let mut tag_vars = ValueMap::default();
        tag_vars.insert("attributes".to_string(), attributes.clone());
        let mut this_tag = ValueMap::default();
        this_tag.insert("hastag".to_string(), CfmlValue::Bool(true));
        this_tag.insert("hasendtag".to_string(), CfmlValue::Bool(has_body));
        tag_vars.insert("thistag".to_string(), CfmlValue::strukt(this_tag));
        let tag_vars = CfmlStruct::new(tag_vars);
        self.base_tag_stack.push(BaseTagEntry {
            name: std::borrow::Cow::Owned(format!("CF{}", tag.name.to_uppercase())),
            tag_vars: Some(tag_vars.clone()),
            capture_depth: 0,
            stem: format!("cf{}", tag.name.to_lowercase()),
        });
        self.custom_tag_stack.push(CustomTagState {
            template_path: String::new(),
            attributes,
            tag_vars,
            exit_tag: false,
            base_tag_depth,
            ext_tag: Some(Box::new(ExtTagRun {
                tag,
                has_body,
                body_depth,
                parent,
                children: Vec::new(),
                pass: 1,
            })),
        });
        Ok(CfmlValue::Null)
    }

    fn ext_tag_end(&mut self, parent_locals: &ValueMap) -> CfmlResult {
        let body = std::mem::take(&mut self.output_buffer);
        self.output_buffer = self.saved_output_buffers.pop().unwrap_or_default();
        let popped = self.custom_tag_stack.pop();
        // The tag stops being an ancestor while its handler runs; the entry is
        // kept so a repeated pass (below) can put it back.
        let base_entry = popped.as_ref().and_then(|s| self.base_tag_stack.get(s.base_tag_depth).cloned());
        if let Some(s) = &popped {
            self.base_tag_stack.truncate(s.base_tag_depth);
        }
        let Some(mut state) = popped.filter(|s| s.ext_tag.is_some()) else {
            return Err(CfmlError::runtime(
                "__cftag_end without a matching extension tag start".to_string(),
            ));
        };
        let attributes = state.attributes.clone();
        let mut run = *state.ext_tag.take().expect("checked above");
        let tag = run.tag;

        let body_value =
            if run.has_body { CfmlValue::string(body) } else { CfmlValue::Null };
        let children = CfmlValue::array(std::mem::take(&mut run.children));
        let mut repeat = false;
        let result = match tag.handler {
            Some(handler) => {
                let outer = self.ext_tag_call.replace(ExtTagCall {
                    pass: run.pass,
                    has_body: run.has_body,
                    repeat: false,
                });
                let called = {
                    let _vm = foreign::VmScope::new(self, Some(parent_locals));
                    handler.call(vec![
                        attributes.clone(),
                        body_value.clone(),
                        children.clone(),
                    ])
                };
                repeat = std::mem::replace(&mut self.ext_tag_call, outer)
                    .is_some_and(|call| call.repeat);
                called?
            }
            None => CfmlValue::Null,
        };

        if repeat {
            // Re-arm for another body pass, as `<cfexit method="loop">` does for
            // a custom tag: the same tag state goes back with a fresh capture
            // buffer and no children, and the `TagLoopBack` codegen emitted
            // right after this call rewinds to the body. This pass's result is
            // discarded: no write-back and no record on the parent.
            run.pass += 1;
            // Back inside its own body: `getBaseTagList()` lists the tag again.
            if let Some(entry) = base_entry {
                self.base_tag_stack.push(entry);
            }
            self.saved_output_buffers.push(std::mem::take(&mut self.output_buffer));
            run.body_depth = self.saved_output_buffers.len();
            state.ext_tag = Some(Box::new(run));
            self.custom_tag_stack.push(state);
            self.pending_tag_loop = true;
            return Ok(CfmlValue::Null);
        }

        // The writes the handler asked for, checked before any is applied so a
        // refused one leaves the caller untouched.
        let mut writes: Vec<(String, CfmlValue)> = Vec::new();
        match &result {
            CfmlValue::Null => {}
            CfmlValue::Struct(out) if !tag.writeback.is_empty() => {
                for (key, value) in out.snapshot().into_iter() {
                    if !tag.is_writeback(&key) {
                        return Err(CfmlError::runtime(format!(
                            "The handler for <cf{}> (extension [{}]) returned [{}], which is \
                             not one of its write-back attributes ({}).",
                            tag.name,
                            tag.module,
                            key,
                            tag.writeback.join(", ")
                        )));
                    }
                    let target = match &attributes {
                        CfmlValue::Struct(a) => a
                            .snapshot()
                            .into_iter()
                            .find(|(k, _)| k.eq_ignore_ascii_case(&key))
                            .map(|(_, v)| v.as_string()),
                        _ => None,
                    };
                    // Only an attribute the caller actually wrote names a
                    // variable; a tag may report every result it has.
                    if let Some(target) = target.filter(|t| !t.trim().is_empty()) {
                        writes.push((target.trim().to_string(), value));
                    }
                }
            }
            _ if !tag.writeback.is_empty() => {
                return Err(CfmlError::runtime(format!(
                    "The handler for <cf{}> (extension [{}]) must return null or a struct \
                     keyed by its write-back attributes ({}).",
                    tag.name,
                    tag.module,
                    tag.writeback.join(", ")
                )));
            }
            // A tag with nothing to write back may return anything; it is kept
            // only as a child's `result`.
            _ => {}
        }

        if let Some((index, offset)) = run.parent {
            let mut record = ValueMap::default();
            record.insert("tag".to_string(), CfmlValue::string(tag.name));
            record.insert("attributes".to_string(), attributes);
            record.insert("body".to_string(), body_value);
            record.insert("offset".to_string(), CfmlValue::Int(offset as i64));
            record.insert("result".to_string(), result);
            // The children this tag collected itself, so a parent can read a
            // nested family (`chart` > `chartseries` > `chartdata`) in one pass.
            record.insert("children".to_string(), children);
            match self.custom_tag_stack.get_mut(index).and_then(|s| s.ext_tag.as_mut()) {
                Some(parent) => parent.children.push(CfmlValue::strukt(record)),
                None => {
                    return Err(CfmlError::runtime(format!(
                        "Tag <cf{}> lost its parent tag before it ended.",
                        tag.name
                    )))
                }
            }
        }

        if !writes.is_empty() {
            // Delivered into the CALLER's frame by the channel `cfquery name=`
            // and `setVariable` use, which resolves dotted paths (`local.doc`,
            // `variables.x`, `arguments.y`) exactly as an assignment would.
            self.pending_result_writeback.get_or_insert_with(Vec::new).extend(writes);
        }
        Ok(CfmlValue::Null)
    }
}

// ---------------------------------------------------------------------------
// Built-in tags in getBaseTagList()
// ---------------------------------------------------------------------------
//
// Lucee lists a built-in tag while its body runs when the tag is a runtime
// object (`<cfsavecontent>`, `<cfsilent>`, `<cflock>`, `<cftransaction>`,
// `<cfprocessingdirective>`, and the body of `<cfquery>`, `<cfmail>` and
// `<cfmailpart>`). Tags compiled inline (`<cfoutput>`, every `<cfloop>`,
// `<cfif>`, `<cfswitch>`, `<cftry>`, `<cfscript>`, a function body, `<cfthread>`)
// are never listed. They carry no data: `getBaseTagData()` skips them. See
// docs/extension-tags-gaps.md for the probes.
impl CfmlVirtualMachine {
    /// The name Lucee lists for the built-in tag whose key a lowering passed to
    /// `__cfsavecontent_start`, or `None` for an unlisted tag.
    pub(crate) fn builtin_base_tag_name(key: &CfmlValue) -> Option<&'static str> {
        let CfmlValue::String(k) = key else { return None };
        Some(match k.as_str() {
            "cfsavecontent" => "CFSAVECONTENT",
            "cfsilent" => "CFSILENT",
            "cfquery" => "CFQUERY",
            "cfmail" => "CFMAIL",
            "cfmailpart" => "CFMAILPART",
            "cfprocessingdirective" => "CFPROCESSINGDIRECTIVE",
            _ => return None,
        })
    }

    /// How many open tags own an `attributes` scope: custom, `cfmodule` and
    /// extension tags. A built-in entry (`<cflock>`, …) never does, so it must not
    /// count when the engine decides whether `attributes` names a tag's scope or a
    /// cfthread's.
    pub(crate) fn data_base_tag_count(&self) -> usize {
        self.base_tag_stack.iter().filter(|e| e.tag_vars.is_some()).count()
    }

    pub(crate) fn push_builtin_base_tag(&mut self, name: &'static str, capture_depth: usize) {
        self.base_tag_stack.push(BaseTagEntry {
            name: std::borrow::Cow::Borrowed(name),
            tag_vars: None,
            capture_depth,
            stem: String::new(),
        });
    }

    /// Remove the innermost built-in entry named `name` and anything left above
    /// it (an inner tag a `break`/`continue` abandoned).
    pub(crate) fn end_builtin_base_tag(&mut self, name: &str) {
        if let Some(pos) = self
            .base_tag_stack
            .iter()
            .rposition(|e| e.tag_vars.is_none() && e.capture_depth == 0 && e.name == name)
        {
            self.base_tag_stack.truncate(pos);
        }
    }

    /// The capture whose buffer sat at `depth` ended: drop its entry, if it had one.
    pub(crate) fn end_capture_base_tag(&mut self, depth: usize) {
        if depth == 0 || self.base_tag_stack.is_empty() {
            return;
        }
        if let Some(pos) = self.base_tag_stack.iter().rposition(|e| e.capture_depth == depth) {
            self.base_tag_stack.truncate(pos);
        }
    }
}
