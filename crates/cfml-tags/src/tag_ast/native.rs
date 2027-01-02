//! Tags built into the tree directly, with no script text for the statement.
//!
//! Each handler reads the tag's attributes and constructs the statement. An
//! attribute VALUE is still an expression written in CFML (`#a + 1#`, `x`, a
//! quoted string with interpolation), so it goes through the expression parser,
//! positioned at the tag. A handler is TOTAL: a value that does not parse, a
//! result variable that is not assignable, or a missing closing tag is the
//! tag's error (a `Fallback` carrying the position), never a hand-over to the
//! text lowering. Only the shell tags (`<cfif>`, `<cfloop>`, ...) have no
//! handler here, and `native` says so with `Ok(false)`; `loops.rs` builds the
//! iterating ones.

use super::*;
use std::collections::HashMap;

struct Tag<'a> {
    attrs: HashMap<String, String>,
    quoted: std::collections::HashSet<String>,
    order: Vec<String>,
    start: usize,
    loc: SourceLocation,
    t: &'a Template,
}

impl Template {
    /// Build `name` natively when a handler exists for it. Returns `Ok(false)`
    /// only for a tag with no handler of its own (a shell tag).
    pub(super) fn native(
        &self,
        i: &mut usize,
        start: usize,
        name_end: usize,
        name: &str,
        out: bool,
        stmts: &mut Vec<Statement>,
    ) -> Result<bool, Fallback> {
        if name == "cfimport" {
            let (attrs, _, tag_end) = tp::parse_tag_attributes(&self.chars, name_end, self.len());
            if let Err(script) = tp::frontend_cfimport(&attrs) {
                let mark = tp::mark_abs('F', start);
                stmts.extend(self.parse_script(format!("{mark}{script}"))?);
            }
            *i = tag_end;
            return Ok(true);
        }
        if name == "cfprocresult" {
            // Declarative: the enclosing `<cfstoredproc>` reads it.
            *i = tp::find_tag_end(&self.chars, name_end, self.len());
            return Ok(true);
        }
        if name == "cfstoredproc" {
            return self.stored_proc(i, start, name_end, stmts);
        }
        if name == "cfspreadsheet" {
            let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(&self.chars, name_end, self.len());
            let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, tag_end), t: self };
            if let Some((target, call)) = tp::cfspreadsheet_parts(&tag.attrs, &tag.quoted) {
                let built = tag.emit(target.as_deref(), &call)?;
                stmts.extend(built);
            }
            *i = tag_end;
            return Ok(true);
        }
        if matches!(name, "cfhtmlhead" | "cfhtmlbody") {
            return self.html_inject(i, start, name_end, name, stmts);
        }
        if name == "cfstatic" {
            return self.static_block(i, start, name_end, stmts);
        }
        if !tp::is_builtin_tag(name) && !name.starts_with("cf_") && name.starts_with("cf") {
            return self.extension_tag(i, start, name_end, name, out, stmts);
        }
        if matches!(name, "cfhttpparam" | "cfqueryparam" | "cfmailparam" | "cfprocparam") {
            let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(&self.chars, name_end, self.len());
            let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, tag_end), t: self };
            let calls = tp::runtime_param_calls(name, &tag.attrs, &tag.quoted);
            let mut built = Vec::new();
            for c in calls {
                let s = tag.emit(None, &c)?;
                built.extend(s);
            }
            stmts.extend(built);
            *i = tag_end;
            return Ok(true);
        }
        if matches!(name, "cfmailpart" | "cfmarkdown" | "cfprocessingdirective") {
            return self.captured(i, start, name_end, name, out, stmts);
        }
        if name == "cftransaction" {
            return self.transaction(i, start, name_end, out, stmts);
        }
        if name == "cfinvoke" {
            return self.invoke(i, start, name_end, stmts);
        }
        if name == "cfmail" {
            return self.mail(i, start, name_end, stmts);
        }
        if name == "cfzip" {
            return self.zip(i, start, name_end, out, stmts);
        }
        if name == "cfexecute" {
            return self.execute(i, start, name_end, stmts);
        }
        if name == "cfswitch" {
            return self.switch(i, start, name_end, out, stmts);
        }
        if name == "cffunction" {
            return self.function(i, start, name_end, out, stmts);
        }
        if name == "cfargument" {
            return self.argument(i, start, name_end, stmts);
        }
        if name == "cfproperty" {
            if !self.in_component.get() {
                let loc = tp::location_of(start, tp::find_tag_end(&self.chars, name_end, self.len()));
                return fb(format!(
                    "Parse error [line {}, col {}]: <cfproperty> is only allowed inside <cfcomponent>",
                    loc.start.line, loc.start.column
                ));
            }
            return self.property(i, start, name_end);
        }
        if matches!(name, "cfquery" | "cfhttp") {
            return self.query_or_http(i, start, name_end, name, stmts);
        }
        if name.starts_with("cf_") || name == "cfmodule" {
            return self.custom_tag(i, start, name_end, name, out, stmts);
        }
        let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(&self.chars, name_end, self.len());
        let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, tag_end), t: self };
        let built: Vec<Statement> = match name {
            "cfbreak" => vec![Statement::Break(Break { label: None, location: tag.loc })],
            "cfcontinue" => vec![Statement::Continue(Continue { label: None, location: tag.loc })],
            "cfrethrow" => vec![Statement::Rethrow(tag.loc)],
            "cfabort" => tag.abort()?,
            "cfsetting" => tag.setting()?,
            "cfflush" => tag.flush()?,
            "cfheader" => tag.header()?,
            "cflocation" => tag.location_tag()?,
            "cfcontent" => tag.content()?,
            "cfcookie" => tag.cookie()?,
            "cfapplication" => tag.application()?,
            "cfthread" => tag.thread()?,
            "cfexit" => {
                let method = tag.attrs.get("method").map(|m| m.trim().to_lowercase()).unwrap_or_else(|| "exittag".to_string());
                vec![tag.call("__cfexit", vec![tag.interpolated(&method)?])]
            }
            "cfdump" => tag.dump()?,
            "cfdirectory" => tag.directory()?,
            "cffile" => {
                let (target, call) = tp::cffile_parts(&tag.attrs, &tag.quoted);
                tag.emit(target.as_deref(), &call)?
            }
            "cfloginuser" => {
                // Each value is a double-quoted string in the lowering, so `#expr#` in it is evaluated.
                let get = |k: &str| tag.attrs.get(k).cloned().unwrap_or_default();
                vec![tag.call(
                    "__cfloginuser",
                    vec![tag.interpolated(&get("name"))?, tag.interpolated(&get("password"))?, tag.interpolated(&get("roles"))?],
                )]
            }
            "cflogout" => vec![tag.call("__cflogout", vec![])],
            "cfimage" => tag.image()?,
            "cfzipparam" => tag.zip_param()?,
            "cflog" => tag.plain_struct("__cflog")?,
            "cfcache" => tag.plain_struct("__cfcache")?,
            "cfadmin" => tag.plain_struct("cfadmin")?,
            "cfdbinfo" => tag.plain_struct("cfdbinfo")?,
            "cfsleep" => tag.sleep()?,
            "cfinclude" => tag.include()?,
            "cfthrow" => tag.throw()?,
            "cfparam" => tag.param()?,
            // Shell tags (`<cfif>`, `<cfloop>`, ...) are built by the front-end itself.
            _ => return Ok(false),
        };
        stmts.extend(built);
        *i = tag_end;
        Ok(true)
    }
}

impl Template {
    /// `<cfsavecontent>`, `<cfsilent>` and `<cflock>`: the body, built in place,
    /// between the calls that capture its output or hold the lock.
    pub(super) fn capture_block(&self, i: &mut usize, start: usize, name_end: usize, name: &str, out: bool) -> Result<Vec<Statement>, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let open_end = tp::find_tag_end(chars, name_end, len);
        let Some(close) = tp::find_closing_tag(chars, open_end, len, name) else { return missing_end(name) };
        let (attrs, quoted, order, _) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, open_end), t: self };
        let mut j = open_end;
        // The body inherits the output context: `#x#` in a `<cflock>` or
        // `<cfsilent>` inside `<cfoutput>` is an expression, as in a savecontent.
        let (body, stop) = self.nodes(&mut j, &[&format!("/{name}")], out)?;
        if !matches!(stop, Stop::Close { .. }) || j != close {
            return fb(format!("<{name}> body did not end at its close tag"));
        }
        let loc = tag.loc;
        let mut built = Vec::new();
        match name {
            "cfsilent" => {
                built.push(cfml_ast::tag_build::call_statement("__cfsavecontent_start", vec![cfml_ast::tag_build::string("cfsilent", loc)], loc));
                built.extend(body);
                built.push(cfml_ast::tag_build::call_statement("__cfsavecontent_end", vec![], loc));
            }
            "cfsavecontent" => {
                // No `variable=`: capture into a frame-local temp (`var`), not an
                // unscoped name that lands in a shared component's `variables`.
                let end = cfml_ast::tag_build::call("__cfsavecontent_end", vec![], loc);
                let store = match tag.attrs.get("variable") {
                    Some(v) => tag.store("variable", v, end)?,
                    None => Statement::Var(Var { name: "__savecontent_result".to_string(), value: Some(end), location: loc }),
                };
                built.push(cfml_ast::tag_build::call_statement("__cfsavecontent_start", vec![cfml_ast::tag_build::string("cfsavecontent", loc)], loc));
                built.extend(body);
                built.push(store);
            }
            _ => {
                // The body is guarded on the acquire result: with
                // throwOnTimeout="false" a lock that times out skips the body
                // (and `__cflock_end` must not run, nothing was acquired).
                let text = tag.literal_struct(|_| true);
                let args = self.expression(&text, start)?;
                // `finally`, not an end at the foot of the body and another in a
                // `catch`: a `return`, `break` or `continue` out of the body must
                // release the lock too. Same shape as the script form's.
                let end = cfml_ast::tag_build::call_statement("__cflock_end", vec![args.clone()], loc);
                let try_stmt = Statement::Try(Try {
                    body,
                    catches: Vec::new(),
                    finally_body: Some(vec![end]),
                    finally_location: Some(SourceLocation::SYNTHETIC),
                    location: loc,
                    generated: true,
                });
                built.push(Statement::If(Box::new(If {
                    condition: cfml_ast::tag_build::call("__cflock_start", vec![args.clone()], loc),
                    then_branch: vec![try_stmt],
                    else_if: Vec::new(),
                    else_branch: None,
                    else_location: None,
                    location: loc,
                    generated: true,
                })));
            }
        }
        *i = tp::find_tag_end(chars, close, len);
        Ok(built)
    }

    /// `<cfthread>` with a body: `__cfthread_run(name, function() { body }, attributes, priority)`.
    /// Any other action takes no body (Lucee skips it) and is built like its bodiless form.
    pub(super) fn thread_block(&self, i: &mut usize, start: usize, name_end: usize) -> Result<Vec<Statement>, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let open_end = tp::find_tag_end(chars, name_end, len);
        let Some(close) = tp::find_closing_tag(chars, open_end, len, "cfthread") else { return missing_end("cfthread") };
        let (attrs, quoted, order, _) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, open_end), t: self };
        let close_end = tp::find_tag_end(chars, close, len);
        let action = tag.attrs.get("action").cloned().unwrap_or_else(|| "run".to_string()).to_lowercase();
        if action != "run" {
            *i = close_end;
            return tag.thread();
        }
        // The body is read with its own end tag as the horizon, so a
        // `<cfthread action="join">` inside it cannot claim that end tag.
        let body = self.range_nodes(open_end, close, false)?;
        let loc = tag.loc;
        // "" = unnamed: __cfthread_run generates a unique name (GH #572).
        let thread_name = tag.attrs.get("name").cloned().unwrap_or_default();
        let name = self.expression(&tag.fmt("name", &thread_name), start)?;
        // Custom attributes (everything but the reserved control attributes) become
        // the thread's `attributes` scope, bound from the parent context at spawn;
        // a value interpolates in the parent, as for any tag.
        let mut pairs = Vec::new();
        for k in &tag.order {
            if matches!(k.to_lowercase().as_str(), "action" | "name" | "priority" | "timeout") {
                continue;
            }
            let raw = tag.attrs.get(k).cloned().unwrap_or_default();
            pairs.push((tag.string(k), self.expression(&tag.fmt(k, &raw), start)?));
        }
        let priority = match tag.order.iter().find(|k| k.eq_ignore_ascii_case("priority")) {
            Some(k) => {
                let raw = tag.attrs.get(k).cloned().unwrap_or_default();
                Some(self.expression(&tag.fmt(k, &raw), start)?)
            }
            None => None,
        };
        let closure = Expression::Closure(Box::new(Closure { params: Vec::new(), body, location: loc, metadata: Vec::new(), arrow: false }));
        let mut args = vec![name, closure];
        // `priority` is the 4th argument; `{}` holds the attributes slot, which
        // the VM reads as "none" when empty.
        if !pairs.is_empty() || priority.is_some() {
            args.push(Expression::Struct(Struct { pairs, ordered: false, location: loc }));
        }
        if let Some(p) = priority {
            args.push(p);
        }
        *i = close_end;
        Ok(vec![cfml_ast::tag_build::call_statement("__cfthread_run", args, loc)])
    }

    /// `<cftransaction>`: a begin / commit-or-rollback / end block around the body
    /// built in place, or a single `__cftransaction_action` call for the
    /// `action="commit|rollback|setsavepoint"` forms.
    fn transaction(&self, i: &mut usize, start: usize, name_end: usize, out: bool, stmts: &mut Vec<Statement>) -> Result<bool, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let action = attrs.get("action").cloned().unwrap_or_else(|| "begin".to_string());
        let nested_action = attrs.contains_key("action") && tp::in_txn_tag();
        let self_closing = tag_end >= 2 && chars[tag_end - 2] == '/';
        let dynamic_action = tp::strip_hashes(&action) != action;
        let attr_expr = |v: &str| {
            let stripped = tp::strip_hashes(v);
            if stripped != v { stripped } else { format!("\"{}\"", v.replace('"', "\"\"")) }
        };
        let savepoint = attrs.get("savepoint").map(|v| attr_expr(v)).unwrap_or_else(|| "\"\"".to_string());
        let action_lower = action.trim().to_lowercase();
        let is_action = dynamic_action || matches!(action_lower.as_str(), "commit" | "rollback" | "setsavepoint");
        let close = if is_action && !nested_action && !self_closing {
            tp::find_closing_tag(chars, tag_end, len, "cftransaction")
        } else {
            None
        };
        let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, tag_end), t: self };
        if is_action && close.is_none() {
            let call = tag.emit(None, &format!("__cftransaction_action({}, {})", attr_expr(&action), savepoint))?;
            stmts.extend(call);
            *i = tag_end;
            return Ok(true);
        }
        if nested_action || self_closing {
            *i = tag_end;
            return Ok(true);
        }
        // A block: begin / commit-or-rollback / end around the body.
        let Some(close) = tp::find_closing_tag(chars, tag_end, len, "cftransaction") else { return missing_end("cftransaction") };
        let end = tp::find_tag_end(chars, close, len);
        let body_text: String = chars[tag_end..close].iter().collect();
        let literal = |raw: &str| self.expression(&format!("\"{}\"", raw.replace('"', "\"\"")), start);
        let isolation = match tag.attrs.get("isolation") {
            Some(iso) => literal(iso)?,
            None => tag.string(""),
        };
        let datasource = match tag.attrs.get("datasource") {
            Some(ds) => {
                let stripped = tp::strip_hashes(ds);
                if &stripped != ds { self.expression(&stripped, start)? } else { literal(ds)? }
            }
            // No datasource attribute: the one the first <cfquery> in the body names.
            None => match tp::extract_datasource_from_body(&body_text) {
                Some(ds) => literal(&ds)?,
                None => tag.string(""),
            },
        };
        let mut j = tag_end;
        let walked = {
            let _guard = tp::TxnTagGuard::enter();
            self.nodes(&mut j, &["/cftransaction"], out)
        };
        let (mut body, stop) = walked?;
        if !matches!(stop, Stop::Close { .. }) || j != close {
            return fb("<cftransaction> body did not end at its close tag");
        }
        // A top-level action tag with a body is a block whose body starts with the action.
        if is_action {
            let call = tag.emit(None, &format!("__cftransaction_action({}, {})", attr_expr(&action), savepoint))?;
            body.splice(0..0, call);
        }
        stmts.extend(cfml_ast::tag_build::transaction_block(isolation, datasource, body, tag.loc));
        *i = end;
        Ok(true)
    }

    /// `<cfinvoke>`: `__cfinvoke(component, method, args)`, assigned to `returnvariable`.
    fn invoke(&self, i: &mut usize, start: usize, name_end: usize, stmts: &mut Vec<Statement>) -> Result<bool, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let (target, call, consumed) = match tp::cfinvoke_parts(chars, start, tag_end, len, &attrs, &quoted, &order) {
            Ok(parts) => parts,
            Err(consumed) => (None, tp::WEBSERVICE_REFUSAL.to_string(), consumed),
        };
        let end = start + consumed;
        let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, end), t: self };
        let built = tag.emit_attr("returnvariable", target.as_deref(), &call)?;
        stmts.extend(built);
        *i = end;
        Ok(true)
    }

    /// Tags that capture their body's output: `<cfmailpart>` (into a mail part),
    /// `<cfmarkdown>` (rendered as markdown) and `<cfprocessingdirective
    /// suppresswhitespace>` (collapsed). `<cfprocessingdirective>` without
    /// whitespace suppression simply runs its body.
    fn captured(&self, i: &mut usize, start: usize, name_end: usize, name: &str, out: bool, stmts: &mut Vec<Statement>) -> Result<bool, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let self_closing = tp::is_self_closing_tag(chars, tag_end);
        let close = if self_closing { None } else { tp::find_closing_tag(chars, tag_end, len, name) };
        let end = close.map(|c| tp::find_tag_end(chars, c, len)).unwrap_or(tag_end);
        let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, end), t: self };
        let mut built = Vec::new();
        match name {
            "cfmailpart" => {
                let lit = tp::cfmailpart_literal(&tag.attrs);
                match close {
                    Some(c) => {
                        let open = tag.emit(None, "__cfsavecontent_start(\"cfmailpart\")")?;
                        built.extend(open);
                        built.extend(self.walk_body(tag_end, c, name, true)?);
                        let app = tag.emit(None, &format!("arrayAppend(__cfmail_parts, structAppend({lit}, {{ body: __cfsavecontent_end() }}))"))?;
                        built.extend(app);
                    }
                    None => {
                        let app = tag.emit(None, &format!("arrayAppend(__cfmail_parts, {lit})"))?;
                        built.extend(app);
                    }
                }
            }
            "cfmarkdown" => {
                let Some(c) = close else { return missing_end("cfmarkdown") };
                let call = format!("markdown(__cfsavecontent_end(), {})", tp::cfmarkdown_options(&tag.attrs, &tag.order));
                let open = tag.emit(None, "__cfsavecontent_start()")?;
                built.extend(open);
                built.extend(self.walk_body(tag_end, c, name, out)?);
                let tail = match tag.attrs.get("variable") {
                    Some(v) => tag.emit(Some(v), &call)?,
                    None => tag.emit(None, &format!("writeOutput({call})"))?,
                };
                built.extend(tail);
            }
            _ => {
                let suppress = tag.attrs.get("suppresswhitespace").is_some_and(|v| matches!(v.to_lowercase().as_str(), "true" | "yes"));
                let Some(c) = close else {
                    *i = end;
                    return Ok(true);
                };
                if suppress {
                    // The argument marks the capture as page output being rewritten:
                    // a break/continue/return out of the body writes what it holds
                    // (Lucee has no capture here at all), where a <cfsavecontent>
                    // body is dropped.
                    let open = tag.emit(None, "__cfsavecontent_start(\"cfprocessingdirective\", true)")?;
                    built.extend(open);
                    built.extend(self.walk_body(tag_end, c, name, out)?);
                    let tail = tag.emit(None, "writeOutput(__cfprocessingdirective_collapse(__cfsavecontent_end()))")?;
                    built.extend(tail);
                } else {
                    built.extend(self.walk_body(tag_end, c, name, out)?);
                }
            }
        }
        stmts.extend(built);
        *i = end;
        Ok(true)
    }

    /// `<cfmail>` with a plain body. Without `</cfmail>`, or with control flow in
    /// the body, the lowering has it (it words the error / builds the body at run time).
    fn mail(&self, i: &mut usize, start: usize, name_end: usize, stmts: &mut Vec<Statement>) -> Result<bool, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let Some(close) = tp::find_closing_tag(chars, tag_end, len, "cfmail") else { return missing_end("cfmail") };
        let end = tp::find_tag_end(chars, close, len);
        let body: String = chars[tag_end..close].iter().collect();
        if tp::cfmail_body_is_dynamic(&body) {
            // The body runs once, its text captured, and the parameters and parts
            // its children declare are collected as it goes; the mail then goes
            // out with all three.
            let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, end), t: self };
            let mut parts = tp::cfmail_option_parts(&tag.attrs, &tag.quoted, &tag.order);
            parts.extend(["params: __cfmail_params", "parts: __cfmail_parts", "body: __cfmail_body"].map(String::from));
            let mark = tp::mark_abs('F', start);
            let mut built = self.parse_script(format!(
                "{mark}var __cfmail_params = [];\nvar __cfmail_parts = [];\n__cfsavecontent_start(\"cfmail\");\n"
            ))?;
            built.extend(self.walk_body(tag_end, close, "cfmail", true)?);
            built.extend(self.parse_script(format!("{mark}var __cfmail_body = __cfsavecontent_end();\n"))?);
            let call = tag.emit(None, &format!("__cfmail({{ {} }})", parts.join(", ")))?;
            built.extend(call);
            stmts.extend(built);
            *i = end;
            return Ok(true);
        }
        let opts = tp::cfmail_plain_options(&body, &attrs, &quoted, &order);
        let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, end), t: self };
        let built = tag.emit(None, &format!("__cfmail({opts})"))?;
        stmts.extend(built);
        *i = end;
        Ok(true)
    }

    /// `<cfzip>`: the call, with the `<cfzipparam>` children of its body collected
    /// into an array at run time (so a param inside `<cfif>` / `<cfloop>` counts).
    fn zip(&self, i: &mut usize, start: usize, name_end: usize, out: bool, stmts: &mut Vec<Statement>) -> Result<bool, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let close = if tp::is_self_closing_tag(chars, tag_end) { None } else { tp::find_closing_tag(chars, tag_end, len, "cfzip") };
        let end = close.map(|c| tp::find_tag_end(chars, c, len)).unwrap_or(tag_end);
        let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, end), t: self };
        let struct_text = tag.literal_struct(|k| k != "name" && k != "variable");
        let mut out_stmts = Vec::new();
        let call = if let Some(c) = close {
            let mut j = tag_end;
            let (body, stop) = self.nodes(&mut j, &["/cfzip"], out)?;
            if !matches!(stop, Stop::Close { .. }) || j != c {
                return fb("<cfzip> body did not end at its close tag");
            }
            let init = tag.emit(Some("__cfzip_params"), "[]")?;
            out_stmts.extend(init);
            out_stmts.extend(body);
            format!("cfzip({struct_text}, __cfzip_params)")
        } else {
            format!("cfzip({struct_text})")
        };
        let (attr, target) = match tag.attrs.get("name") {
            Some(t) => ("name", Some(t.as_str())),
            None => ("variable", tag.attrs.get("variable").map(|s| s.as_str())),
        };
        let call_stmt = tag.emit_attr(attr, target, &call)?;
        out_stmts.extend(call_stmt);
        stmts.extend(out_stmts);
        *i = end;
        Ok(true)
    }

    /// `<cfexecute>`: a `__cfexecute` call; with `variable=` its output (and
    /// error output) are copied out of a frame-local result.
    fn execute(&self, i: &mut usize, start: usize, name_end: usize, stmts: &mut Vec<Statement>) -> Result<bool, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let close = tp::find_closing_tag(chars, tag_end, len, "cfexecute");
        let end = close.map(|c| tp::find_tag_end(chars, c, len)).unwrap_or(tag_end);
        let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, end), t: self };
        let fmt = |k: &str| tp::format_attr_value(&tag.attrs[k], tag.quoted.contains(k));
        let mut opts = vec![format!("name: {}", tag.attrs.get("name").map(|_| fmt("name")).unwrap_or_else(|| tp::format_attr_value("", false)))];
        for k in ["arguments", "timeout"] {
            if tag.attrs.contains_key(k) {
                opts.push(format!("{k}: {}", fmt(k)));
            }
        }
        let variable = tag.attrs.get("variable").cloned();
        if variable.is_some() {
            opts.push("variable: true".to_string());
            // The assignments built below do not run when the call raises; the
            // names let the handler assign the variables on that path.
            let literal = |n: &str| format!("\"{}\"", n.trim().replace('"', "\"\""));
            if let Some(v) = variable.as_ref().filter(|v| !v.contains('#')) {
                opts.push(format!("__outvar: {}", literal(v)));
            }
            if let Some(e) = tag.attrs.get("errorvariable").filter(|e| !e.contains('#')) {
                opts.push(format!("__errvar: {}", literal(e)));
            }
        }
        if let Some(c) = close {
            let body: String = chars[tag_end..c].iter().collect();
            if !body.trim().is_empty() {
                opts.push(format!("body: \"{}\"", body.trim().replace('"', "\"\"")));
            }
        }
        let call = format!("__cfexecute({{ {} }})", opts.join(", "));
        let mut built = Vec::new();
        match variable {
            Some(var) => {
                let tmp = self.parse_script(format!("{}var __cfexec_tmp = {call};\n", tp::mark_abs('F', start)))?;
                built.extend(tmp);
                let a = tag.emit_attr("variable", Some(&var), "__cfexec_tmp.output")?;
                built.extend(a);
                if let Some(ev) = tag.attrs.get("errorvariable") {
                    let a = tag.emit_attr("errorvariable", Some(ev), "__cfexec_tmp.error")?;
                    built.extend(a);
                }
            }
            None => {
                let a = tag.emit(None, &call)?;
                built.extend(a);
            }
        }
        stmts.extend(built);
        *i = end;
        Ok(true)
    }

    /// `<cfswitch>` with its `<cfcase>` / `<cfdefaultcase>` children. Anything
    /// else between them is ignored, as the lowering did.
    fn switch(&self, i: &mut usize, start: usize, name_end: usize, out: bool, stmts: &mut Vec<Statement>) -> Result<bool, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let (attrs, _, open_end) = tp::parse_tag_attributes(chars, name_end, len);
        let Some(close) = tp::find_closing_tag(chars, open_end, len, "cfswitch") else { return missing_end("cfswitch") };
        let end = tp::find_tag_end(chars, close, len);
        let loc = tp::location_of(start, end);
        let expr_text = tp::strip_hashes(&attrs.get("expression").cloned().unwrap_or_default());
        let expression = self.condition(&expr_text, start, Some("expression"))?;
        let mut cases = Vec::new();
        let mut default_case = None;
        let mut default_location = None;
        let mut j = open_end;
        while j < close {
            // A tag written inside a comment is not a case.
            if self.comment_open_at(j) {
                j = self.comment_end(j);
                continue;
            }
            if chars[j] != '<' {
                j += 1;
                continue;
            }
            let ahead: String = chars[j..(j + 16).min(len)].iter().collect::<String>().to_lowercase();
            let is_default = ahead.starts_with("<cfdefaultcase");
            if !is_default && !ahead.starts_with("<cfcase") {
                j += 1;
                continue;
            }
            let tag = if is_default { "cfdefaultcase" } else { "cfcase" };
            let case_start = j;
            let mut ne = j + 1;
            while ne < len && chars[ne].is_alphanumeric() {
                ne += 1;
            }
            let (case_attrs, _, case_open_end) = tp::parse_tag_attributes(chars, ne, len);
            let Some(case_close) = tp::find_closing_tag(chars, case_open_end, len, tag) else {
                j += 1;
                continue;
            };
            let mut k = case_open_end;
            let (mut body, stop) = self.nodes(&mut k, &[&format!("/{tag}")], out)?;
            if !matches!(stop, Stop::Close { .. }) || k != case_close {
                return fb(format!("<{tag}> body did not end at its close tag"));
            }
            let case_end = tp::find_tag_end(chars, case_close, len);
            let case_loc = tp::location_of(case_start, case_end);
            if is_default {
                default_case = Some(body);
                default_location = Some(case_loc);
            } else {
                // The `break` ending a case is the tag's own scaffolding (`<cfcase>` does not fall through).
                body.push(Statement::Break(Break { label: None, location: tp::location_of(case_close, case_end).generated() }));
                let value = case_attrs.get("value").cloned().unwrap_or_default();
                let texts: Vec<String> = if value.trim().is_empty() {
                    vec!["\"\"".to_string()]
                } else {
                    value
                        .split(',')
                        .map(|v| v.trim())
                        .filter(|v| !v.is_empty())
                        .map(|v| {
                            let v = tp::strip_hashes(v);
                            if v.parse::<f64>().is_ok() { v } else { format!("\"{}\"", tp::escape_for_string_literal(&v)) }
                        })
                        .collect()
                };
                let mut values = Vec::new();
                for t in texts {
                    let e = self.expression(&t, case_start)?;
                    values.push(e);
                }
                cases.push(SwitchCase { values, body, location: case_loc });
            }
            j = case_end;
        }
        stmts.push(Statement::Switch(Box::new(Switch { expression, cases, default_case, default_location, location: loc })));
        *i = end;
        Ok(true)
    }

    /// `<cfcomponent>`: the declaration is read from the open tag's attributes
    /// and its members are the elements inside.
    pub(super) fn component(&self, start: usize, name_end: usize) -> Result<Statement, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let open_end = tp::find_tag_end(chars, name_end, len);
        let Some(close) = tp::find_closing_tag(chars, open_end, len, "cfcomponent") else { return missing_end("cfcomponent") };
        let (attrs, _, order, _) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let mut spec = ComponentSpec::new(tp::location_of(start, open_end));
        // The name is the file's (Lucee/ACF ignore `<cfcomponent name="…">`:
        // `getMetaData().name` is the filename), so it is not read.
        if let Some(extends) = attrs.get("extends") {
            spec.set_extends(extends.clone());
        }
        if let Some(implements) = attrs.get("implements") {
            spec.implements.extend(split_list(implements));
        }
        for k in &order {
            if matches!(k.as_str(), "name" | "extends" | "implements") {
                continue;
            }
            if let Some(v) = attrs.get(k) {
                spec.attribute(header_key(k), header_value(v));
            }
        }
        let (members, props, statics) = self.members(open_end, close, "cfcomponent")?;
        spec.properties.extend(props);
        spec.static_body.extend(statics);
        for m in members {
            match m {
                Statement::FunctionDecl(f) => spec.functions.push(f.func),
                other => spec.body.push(other),
            }
        }
        Ok(Statement::ComponentDecl(Box::new(ComponentDecl { component: spec.build() })))
    }

    /// `<cfinterface>`: its attributes and the `<cffunction>` signatures inside.
    pub(super) fn interface(&self, start: usize, name_end: usize) -> Result<Statement, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let open_end = tp::find_tag_end(chars, name_end, len);
        let Some(close) = tp::find_closing_tag(chars, open_end, len, "cfinterface") else { return missing_end("cfinterface") };
        let (attrs, _, order, _) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let mut spec = InterfaceSpec::new(tp::location_of(start, open_end));
        // The name is the file's, as for a component.
        for k in &order {
            if k == "name" {
                continue;
            }
            if let Some(v) = attrs.get(k) {
                spec.attribute(header_key(k), header_value(v));
            }
        }
        let (members, _props, _statics) = self.members(open_end, close, "cfinterface")?;
        for m in members {
            if let Statement::FunctionDecl(f) = m {
                spec.functions.push(f.func);
            }
        }
        Ok(Statement::InterfaceDecl(Box::new(InterfaceDecl { interface: spec.build() })))
    }

    /// The elements between the open tag of a component or interface and its
    /// close, read as its members: the statements, the `<cfproperty>`s and the
    /// `<cfstatic>` blocks.
    fn members(&self, open_end: usize, close: usize, what: &str) -> Result<(Vec<Statement>, Vec<Property>, Vec<Statement>), Fallback> {
        let was = self.in_component.replace(true);
        let outer_props = self.properties.take();
        let outer_static = self.static_body.take();
        let mut j = open_end;
        let walked = self.nodes(&mut j, &[&format!("/{what}")], false);
        self.in_component.set(was);
        let props = self.properties.replace(outer_props);
        let statics = self.static_body.replace(outer_static);
        let (members, stop) = walked?;
        if !matches!(stop, Stop::Close { .. }) || j != close {
            return fb(format!("<{what}> body did not end at its close tag"));
        }
        Ok((members, props, statics))
    }

    /// `<cfproperty>` inside a component: a property of it. `name` comes first,
    /// then the other attributes in source order (they are preserved into the
    /// component metadata and feed identity hashes, so their order is data).
    fn property(&self, i: &mut usize, start: usize, name_end: usize) -> Result<bool, Fallback> {
        let end = self.element_end(name_end, "cfproperty");
        let (attrs, _, order, tag_end) = tp::parse_tag_attributes_ordered(&self.chars, name_end, self.len());
        let mut spec = PropertySpec::new(tp::location_of(start, tag_end));
        if attrs.is_empty() {
            spec.name = "unknown".to_string();
        }
        if let Some(name) = attrs.get("name") {
            spec.attribute("name", header_value(name));
        }
        for k in &order {
            if k == "name" {
                continue;
            }
            let Some(v) = attrs.get(k) else { continue };
            if k == "default" {
                // The default is an expression: a quoted string, interpolated.
                spec.default = Some(self.expression(&format!("\"{}\"", v.replace('"', "\"\"")), start)?);
            } else {
                spec.attribute(k, header_value(v));
            }
        }
        self.properties.borrow_mut().push(spec.build());
        *i = end;
        Ok(true)
    }

    /// The default of a `<cfargument>`: `if (isNull(arguments.x)) { arguments.x = default; }`,
    /// scaffolding (flagged generated, it is not a decision of the source).
    fn argument_default(&self, start: usize, name_end: usize) -> Result<Vec<Statement>, Fallback> {
        let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(&self.chars, name_end, self.len());
        let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, tag_end), t: self };
        let Some(raw) = tag.attrs.get("default") else { return Ok(Vec::new()) };
        let name = tag.attrs.get("name").cloned().unwrap_or_default();
        // A quoted default interpolates `#...#` segments and keeps the literal
        // text; a bare `#expr#` keeps its native type; an unquoted default is an
        // expression or a literal.
        let text = if tag.quoted.contains("default") {
            match tp::single_hash_expr(raw) {
                Some(expr) => format!("({expr})"),
                None => tp::format_attr_value(raw, true),
            }
        } else {
            tp::format_attr_value(raw, false)
        };
        let target = self.expression(&format!("arguments.{name}"), start)?;
        let value = self.expression(&text, start)?;
        // Lucee never records an argument's default as a statement: the whole scaffold carries
        // generated locations (same lines, for errors; not counted by coverage).
        let mut assign = tag.assign(target.clone(), value);
        if let Statement::Expression(e) = &mut assign {
            e.location = e.location.generated();
        }
        Ok(vec![Statement::If(Box::new(If {
            condition: Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(tag.ident("isNull")),
                arguments: vec![target],
                location: tag.loc,
            })),
            then_branch: vec![assign],
            else_if: Vec::new(),
            else_branch: None,
            else_location: None,
            location: tag.loc.generated(),
            generated: true,
        }))])
    }

    /// A `<cfargument>` the enclosing function's declaration did not take (the
    /// declaration holds the contiguous run after the open tag): it only tests
    /// its default.
    fn argument(&self, i: &mut usize, start: usize, name_end: usize, stmts: &mut Vec<Statement>) -> Result<bool, Fallback> {
        stmts.extend(self.argument_default(start, name_end)?);
        *i = tp::find_tag_end(&self.chars, name_end, self.len());
        Ok(true)
    }

    /// `<cffunction>` with its `<cfargument>`s: the declaration comes from the
    /// open tag and the arguments, the body is the elements up to `</cffunction>`.
    fn function(&self, i: &mut usize, start: usize, name_end: usize, out: bool, stmts: &mut Vec<Statement>) -> Result<bool, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let open_end = tp::find_tag_end(chars, name_end, len);
        if tp::is_self_closing_tag(chars, open_end) {
            return missing_end("cffunction");
        }
        let Some(close) = tp::find_closing_tag(chars, open_end, len, "cffunction") else { return missing_end("cffunction") };
        let (attrs, _, order, _) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let loc = tp::location_of(start, open_end);
        let name = attrs.get("name").map(|n| n.trim().to_string()).unwrap_or_default();
        if name.is_empty() {
            return fb(format!(
                "Parse error [line {}, col {}]: <cffunction> needs a name",
                loc.start.line, loc.start.column
            ));
        }
        let mut spec = FunctionSpec::new(name, loc);
        let access = match attrs.get("access").map(|a| a.trim().to_lowercase()).as_deref() {
            Some("private") => AccessModifier::Private,
            Some("remote") => AccessModifier::Remote,
            Some("package") => AccessModifier::Package,
            _ => AccessModifier::Public,
        };
        let return_type = attrs.get("returntype").map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        spec.declared(access, false, return_type);
        // `output` is carried through as function metadata: `output="false"`
        // suppresses the body's output at run time. Then every other
        // attribute (`hint`, `description`, `roles`, WireBox's `provider` /
        // `inject`, …) in source order. A name is words joined by `:` or `-`
        // (`rest:uri`, `data-x`), which Lucee keeps as written.
        if let Some(output) = attrs.get("output") {
            spec.metadata.push(("output".to_string(), output.clone()));
        }
        for k in &order {
            if matches!(k.as_str(), "name" | "access" | "returntype" | "output")
                || !k.split([':', '-']).all(|word| {
                    word.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                        && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                })
            {
                continue;
            }
            if let Some(v) = attrs.get(k) {
                spec.metadata.push((k.clone(), v.clone()));
            }
        }
        // `output="true"` means the body is processed AS IF INSIDE <cfoutput>
        // (`#expr#` interpolates, `##` is a literal `#`). An omitted attribute
        // emits the body raw and `output="false"` suppresses it at run time.
        // Declared inside `<cfoutput>` with no `output` attribute, the body is
        // processed as inside it too (Lucee).
        let output_true = attrs.get("output").map_or(out, |v| {
            let v = v.trim();
            v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes") || v == "1"
        });
        // The declaration is read from the open tag and every argument it declares.
        let (args, args_end) = tp::scan_cfargument_run(chars, open_end, len);
        if args_end > close {
            return missing_end("cffunction");
        }
        for (_, arg_name_end) in args {
            let (a, _, o, _) = tp::parse_tag_attributes_ordered(chars, arg_name_end, len);
            let Some(arg_name) = a.get("name") else { continue };
            let mut p = ParamSpec::new(arg_name.clone());
            // A defaulted argument is optional even if marked required.
            p.required = !a.contains_key("default")
                && a.get("required").is_some_and(|v| matches!(tp::strip_hashes(v).trim().to_lowercase().as_str(), "true" | "yes" | "1"));
            // An argument without a type is `any`.
            p.param_type = Some(a.get("type").map(|t| t.trim()).filter(|t| !t.is_empty()).unwrap_or("any").to_string());
            for k in &o {
                if matches!(k.as_str(), "name" | "type" | "required" | "default") {
                    continue;
                }
                if let Some(v) = a.get(k) {
                    p.annotations.push((arg_key(k), header_value(v)));
                }
            }
            spec.params.push(p);
        }
        // The body is every element after the open tag, the arguments' default
        // tests (scaffolding) and the text between them included, read outside the
        // component's own members.
        let was = self.in_component.replace(false);
        let outer_props = self.properties.take();
        let mut j = open_end;
        let walked = self.nodes(&mut j, &["/cffunction"], output_true);
        self.in_component.set(was);
        self.properties.replace(outer_props);
        let (body, stop) = walked?;
        if !matches!(stop, Stop::Close { .. }) || j != close {
            return fb("<cffunction> body did not end at its close tag");
        }
        spec.body = body;
        stmts.push(Statement::FunctionDecl(Box::new(FunctionDecl { func: spec.build() })));
        *i = tp::find_tag_end(chars, close, len);
        Ok(true)
    }
}

/// A component/interface attribute key: `a:b` is the metadata key `a_b`.
fn header_key(k: &str) -> String {
    match k.split_once(':') {
        Some((prefix, suffix)) => namespaced_key(prefix, suffix),
        None => k.to_string(),
    }
}

/// An argument annotation key: `colddoc:generic` stays as written.
fn arg_key(k: &str) -> String {
    k.to_string()
}

/// The value of a declaration attribute: literal text, in which `##` is one `#`.
fn header_value(v: &str) -> String {
    v.replace("##", "#")
}

impl Template {
    /// `<cfstoredproc>`. The call and the unpacking of its results are scaffolding
    /// built from attributes, so they come as script text (marked generated); the
    /// body, which can hold the user's own control flow around the parameters, is
    /// built in place.
    fn stored_proc(&self, i: &mut usize, start: usize, name_end: usize, stmts: &mut Vec<Statement>) -> Result<bool, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let (attrs, _quoted, _order, tag_end) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        // The tag needs no end tag (Lucee): `<cfstoredproc … />`, or one left open, is a
        // call with no parameters or result sets of its own.
        let closer = if tp::is_self_closing_tag(chars, tag_end) { None } else { tp::find_closing_tag(chars, tag_end, len, "cfstoredproc") };
        let close = closer.unwrap_or(tag_end);
        let end = if closer.is_some() { tp::find_tag_end(chars, close, len) } else { tag_end };
        let body: String = chars[tag_end..close].iter().collect();
        let mark = tp::mark_abs('F', start);
        let mut built = if let Some(script) = tp::cfstoredproc_plain_script(&attrs, &body) {
            // Parameters and result sets are all attributes of the children.
            let mut g = self.parse_script(format!("{mark}{script}"))?;
            mark_generated(&mut g);
            g
        } else {
            let mut head = self.parse_script(format!("{mark}var __cfproc_params = [];\n"))?;
            mark_generated(&mut head);
            let mid = self.walk_body(tag_end, close, "cfstoredproc", false)?;
            let mut tail = self.parse_script(format!("{mark}{}", tp::cfstoredproc_dynamic_tail(&attrs, &body)))?;
            mark_generated(&mut tail);
            head.extend(mid);
            head.extend(tail);
            head
        };
        stmts.append(&mut built);
        *i = end;
        Ok(true)
    }

    /// `<prefix:tag>` of a `<cfimport>`ed taglib: a call into the custom-tag
    /// runtime for the template the taglib maps the tag to, around the body.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn imported_tag(&self, i: &mut usize, start: usize, name_end: usize, full: &str, closing: bool, out: bool, stmts: &mut Vec<Statement>) -> Result<(), Fallback> {
        let (chars, len) = (&self.chars, self.len());
        if closing {
            // Nothing opened it: ignored, as the lowering did.
            *i = tp::find_tag_end(chars, name_end, len);
            return Ok(());
        }
        let colon = chars[start + 1..name_end].iter().position(|c| *c == ':').map(|p| start + 1 + p);
        let Some(colon) = colon else { return fb("internal error: an imported tag without a prefix") };
        let prefix: String = chars[start + 1..colon].iter().collect();
        let tag_name: String = chars[colon + 1..name_end].iter().collect();
        let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let close = tp::find_closing_tag(chars, tag_end, len, full);
        let end = close.map(|c| tp::find_tag_end(chars, c, len)).unwrap_or(tag_end);
        let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, end), t: self };
        let (path_text, name_text) = tp::imported_tag_target(&prefix, &tag_name);
        let path = self.expression(&path_text, start)?;
        let name_expr = self.expression(&name_text, start)?;
        let mut pairs = Vec::new();
        for k in &tag.order {
            let Some(v) = tag.value(k)? else { continue };
            pairs.push((tag.string(k), v));
        }
        let attrs_expr = Expression::Struct(Struct { pairs, ordered: false, location: tag.loc });
        let mut built = Vec::new();
        match close {
            Some(c) => {
                let body = self.walk_range_to_close(tag_end, c, full, out)?;
                built.push(tag.call("__cfcustomtag_start", vec![path, attrs_expr, name_expr]));
                built.extend(body);
                built.push(tag.call("__cfcustomtag_end", vec![]));
            }
            None => {
                let run_end = tp::is_self_closing_tag(chars, tag_end);
                built.push(tag.call("__cfcustomtag", vec![path, attrs_expr, tag.literal(LiteralValue::Bool(run_end)), name_expr]));
            }
        }
        stmts.extend(built);
        *i = end;
        Ok(())
    }

    /// Like [`walk_body`], for a closing tag whose name has a prefix.
    fn walk_range_to_close(&self, from: usize, close: usize, full: &str, out: bool) -> Result<Vec<Statement>, Fallback> {
        let mut j = from;
        let (body, stop) = self.nodes(&mut j, &[&format!("/{}", full.to_lowercase())], out)?;
        if !matches!(stop, Stop::Close { .. }) || j != close {
            return fb(format!("<{full}> body did not end at its close tag"));
        }
        Ok(body)
    }

    /// `<cfhtmlhead>` / `<cfhtmlbody>`: text for the response's head or body,
    /// from the `text` attribute or the element's body taken verbatim.
    fn html_inject(&self, i: &mut usize, start: usize, name_end: usize, name: &str, stmts: &mut Vec<Statement>) -> Result<bool, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let close = tp::find_closing_tag(chars, tag_end, len, name);
        let end = close.map(|c| tp::find_tag_end(chars, c, len)).unwrap_or(tag_end);
        let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, end), t: self };
        let f = if name == "cfhtmlhead" { "__cfhtmlhead" } else { "__cfhtmlbody" };
        let arg = match close {
            Some(c) => {
                let body: String = chars[tag_end..c].iter().collect();
                format!("\"{}\"", tp::escape_for_string_literal(&body))
            }
            None => {
                let raw = tag.attrs.get("text").cloned().unwrap_or_default();
                tp::format_attr_value(&raw, tag.quoted.contains("text"))
            }
        };
        let built = tag.emit(None, &format!("{f}({arg})"))?;
        stmts.extend(built);
        *i = end;
        Ok(true)
    }

    /// `<cfstatic>` in a component: its body is the component's static block.
    fn static_block(&self, i: &mut usize, start: usize, name_end: usize, _stmts: &mut Vec<Statement>) -> Result<bool, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let open_end = tp::find_tag_end(chars, name_end, len);
        let Some(close) = tp::find_closing_tag(chars, open_end, len, "cfstatic") else { return missing_end("cfstatic") };
        if !self.in_component.get() {
            return fb(format!(
                "Parse error [line {}, col {}]: <cfstatic> is only allowed inside <cfcomponent>",
                tp::location_of(start, open_end).start.line,
                tp::location_of(start, open_end).start.column
            ));
        }
        let was = self.in_component.replace(false);
        let body = self.walk_body(open_end, close, "cfstatic", false);
        self.in_component.set(was);
        self.static_body.borrow_mut().extend(body?);
        *i = tp::find_tag_end(chars, close, len);
        Ok(true)
    }

    /// A `cf...` tag the engine has no tag of its own for: resolved at run time
    /// against the tags `.rcx` extensions provide (GH #560), around its body.
    fn extension_tag(&self, i: &mut usize, start: usize, name_end: usize, name: &str, out: bool, stmts: &mut Vec<Statement>) -> Result<bool, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let bare = tp::extension_tag_name(name);
        let close = if tp::is_self_closing_tag(chars, tag_end) { None } else { tp::find_closing_tag(chars, tag_end, len, name) };
        let end = close.map(|c| tp::find_tag_end(chars, c, len)).unwrap_or(tag_end);
        let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, end), t: self };
        let Some(bare) = bare else {
            // Not a well-formed tag name: a run-time error naming it.
            let shown: String = chars[start + 1..name_end].iter().collect();
            let built = tag.emit(None, &format!("throw(\"Tag <{shown}> is not implemented.\")"))?;
            stmts.extend(built);
            *i = tag_end;
            return Ok(true);
        };
        let mut pairs = Vec::new();
        for k in &tag.order {
            let Some(v) = tag.value(k)? else { continue };
            pairs.push((tag.string(k), v));
        }
        let attrs_expr = Expression::Struct(Struct { pairs, ordered: false, location: tag.loc });
        let mut built = Vec::new();
        let has_body = close.is_some();
        built.push(tag.call("__cftag_start", vec![tag.string(bare), attrs_expr, tag.literal(LiteralValue::Bool(has_body))]));
        if let Some(c) = close {
            built.extend(self.walk_body(tag_end, c, name, out)?);
        }
        built.push(tag.call("__cftag_end", vec![]));
        stmts.extend(built);
        *i = end;
        Ok(true)
    }

    /// The elements between `from` and the closing tag at `close`, as statements.
    fn walk_body(&self, from: usize, close: usize, name: &str, out: bool) -> Result<Vec<Statement>, Fallback> {
        let mut j = from;
        let (body, stop) = self.nodes(&mut j, &[&format!("/{name}")], out)?;
        if !matches!(stop, Stop::Close { .. }) || j != close {
            return fb(format!("<{name}> body did not end at its close tag"));
        }
        Ok(body)
    }

    /// A `<cfquery>` / `<cfhttp>` whose body has control flow: the body runs, and
    /// collects the SQL text (and the bound parameters), or the request
    /// parameters, in run-time accumulators the call then reads.
    #[allow(clippy::too_many_arguments)]
    fn dynamic_body(
        &self,
        i: &mut usize,
        name: &str,
        tag: &Tag,
        tag_end: usize,
        close: usize,
        end: usize,
        stmts: &mut Vec<Statement>,
    ) -> Result<bool, Fallback> {
        let mut built = Vec::new();
        if name == "cfquery" {
            let opts = tp::cfquery_options(&tag.attrs, &tag.order);
            let init = tag.emit(Some("__cfquery_params"), "[]")?;
            let start_call = tag.emit(None, if name == "cfquery" { "__cfsavecontent_start(\"cfquery\")" } else { "__cfsavecontent_start()" })?;
            let call = tag.emit(None, &format!("queryExecute(__cfsavecontent_end(), __cfquery_params, {opts})"))?;
            built.extend(init);
            built.extend(start_call);
            built.extend(self.walk_body(tag_end, close, name, true)?);
            built.extend(call);
        } else {
            let mut parts = tp::cfhttp_option_parts(&tag.attrs, &tag.quoted, &tag.order);
            parts.push("params: __cfhttp_params".to_string());
            let result = tag.attrs.get("result").cloned().unwrap_or_else(|| "cfhttp".to_string());
            let init = tag.emit(Some("__cfhttp_params"), "[]")?;
            let call = tag.emit_attr("result", Some(&result), &format!("cfhttp({{ {} }})", parts.join(", ")))?;
            built.extend(init);
            built.extend(self.walk_body(tag_end, close, name, false)?);
            built.extend(call);
        }
        stmts.extend(built);
        *i = end;
        Ok(true)
    }

    /// `<cfquery>` / `<cfhttp>` whose body is plain (SQL, or `<cfhttpparam>`
    /// children). Anything with control flow in the body is left to the lowering.
    fn query_or_http(
        &self,
        i: &mut usize,
        start: usize,
        name_end: usize,
        name: &str,
        stmts: &mut Vec<Statement>,
    ) -> Result<bool, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let close = tp::find_closing_tag(chars, tag_end, len, name);
        let tag_loc_end = close.map(|c| tp::find_tag_end(chars, c, len)).unwrap_or(tag_end);
        let loc = tp::location_of(start, tag_loc_end);
        let body: Option<String> = close.map(|c| chars[tag_end..c].iter().collect());
        let tag = Tag { attrs, quoted, order, start, loc, t: self };
        if let (Some(b), Some(c)) = (&body, close) {
            let dynamic = if name == "cfquery" { tp::cfquery_body_is_dynamic(b) } else { tp::cfhttp_body_is_dynamic(b) };
            if dynamic {
                return self.dynamic_body(i, name, &tag, tag_end, c, tag_loc_end, stmts);
            }
        }
        if name == "cfquery" {
            // No `</cfquery>`: Lucee does not reject it at compile time but fails
            // at run time, as a query with no SQL.
            let Some(body) = body else {
                let built = tag.emit(
                    None,
                    "throw(type=\"Application\", message=\"You need to define the attribute [SQL] or define the SQL in the body of the tag.\")",
                )?;
                stmts.extend(built);
                *i = tag_end;
                return Ok(true);
            };
            let (sql, params, opts) = tp::cfquery_plain_parts(&body, &tag.attrs, &tag.order);
            let (sql, params, opts) = (self.expression(&sql, start)?, self.expression(&params, start)?, self.expression(&opts, start)?);
            stmts.push(tag.call("queryExecute", vec![sql, params, opts]));
        } else {
            let opts = tp::cfhttp_plain_options(body.as_deref(), &tag.attrs, &tag.quoted, &tag.order);
            let result = tag.attrs.get("result").cloned().unwrap_or_else(|| "cfhttp".to_string());
            let opts = self.expression(&opts, start)?;
            let call = Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(tag.ident("cfhttp")),
                arguments: vec![opts],
                location: loc,
            }));
            stmts.push(tag.store("result", &result, call)?);
        }
        *i = tag_loc_end;
        Ok(true)
    }
}

impl Template {
    /// `<cf_name ...>` and `<cfmodule ...>`: a call to the custom-tag runtime,
    /// around the body when there is one. The body belongs to the template that
    /// wrote it, so it keeps the surrounding output context (GH #363).
    fn custom_tag(
        &self,
        i: &mut usize,
        start: usize,
        name_end: usize,
        name: &str,
        out: bool,
        stmts: &mut Vec<Statement>,
    ) -> Result<bool, Fallback> {
        let (chars, len) = (&self.chars, self.len());
        let (attrs, quoted, order, tag_end) = tp::parse_tag_attributes_ordered(chars, name_end, len);
        let tag = Tag { attrs, quoted, order, start, loc: tp::location_of(start, tag_end), t: self };
        let (path, skip): (Expression, &[&str]) = if name == "cfmodule" {
            if let Some(t) = tag.attrs.get("template") {
                let text = tp::format_attr_value(t, tag.quoted.contains("template"));
                (self.expression(&text, start)?, &["template"])
            } else if let Some(n) = tag.attrs.get("name") {
                let text = format!("\"__name:\" & ({})", tp::format_attr_value(n, tag.quoted.contains("name")));
                (self.expression(&text, start)?, &["template"])
            } else {
                // A module with neither attribute does nothing.
                *i = tag_end;
                return Ok(true);
            }
        } else {
            (tag.string(&format!("__cf_:{}", &name[3..])), &[])
        };
        let uses_template = tag.attrs.contains_key("template");
        let mut pairs = Vec::new();
        for k in &tag.order {
            let kl = k.to_lowercase();
            if skip.contains(&kl.as_str()) || (name == "cfmodule" && kl == "name" && !uses_template) {
                continue;
            }
            let v = tag.value(k)?.unwrap_or(Expression::Empty);
            pairs.push((tag.string(k), v));
        }
        let attrs_expr = Expression::Struct(Struct { pairs, ordered: false, location: tag.loc });
        match tp::find_closing_tag(chars, tag_end, len, name) {
            Some(close) => {
                let mut j = tag_end;
                let (body, stop) = self.nodes(&mut j, &[&format!("/{name}")], out)?;
                if !matches!(stop, Stop::Close { .. }) || j != close {
                    return fb(format!("<{name}> body did not end at its close tag"));
                }
                stmts.push(tag.call("__cfcustomtag_start", vec![path, attrs_expr]));
                stmts.extend(body);
                stmts.push(tag.call("__cfcustomtag_end", vec![]));
                *i = tp::find_tag_end(chars, close, len);
            }
            None => {
                let run_end = tp::is_self_closing_tag(chars, tag_end);
                stmts.push(tag.call(
                    "__cfcustomtag",
                    vec![path, attrs_expr, tag.literal(LiteralValue::Bool(run_end))],
                ));
                *i = tag_end;
            }
        }
        Ok(true)
    }
}

impl Tag<'_> {
    fn ident(&self, name: &str) -> Expression {
        Expression::Identifier(Identifier { name: name.to_string(), location: self.loc })
    }

    fn literal(&self, v: LiteralValue) -> Expression {
        Expression::Literal(Literal { value: v, location: self.loc })
    }

    fn string(&self, s: &str) -> Expression {
        self.literal(LiteralValue::String(s.to_string()))
    }

    /// A tag attribute that the lowering wrote as a double-quoted string literal: a `"` is doubled, and
    /// `#expr#` in it is evaluated when the string is built (a plain `string()` would pass it as text).
    fn interpolated(&self, raw: &str) -> Result<Expression, Fallback> {
        self.t.expression(&format!("\"{}\"", raw.replace('"', "\"\"")), self.start)
    }

    fn call(&self, name: &str, arguments: Vec<Expression>) -> Statement {
        Statement::Expression(ExpressionStatement {
            expr: Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(self.ident(name)),
                arguments,
                location: self.loc,
            })),
            location: self.loc,
        })
    }

    /// The value of attribute `key` as an expression, as the lowering reads it.
    fn value(&self, key: &str) -> Result<Option<Expression>, Fallback> {
        let Some(raw) = self.attrs.get(key) else { return Ok(None) };
        let text = tp::format_attr_value(raw, self.quoted.contains(key));
        self.t.expression(&text, self.start).map(Some)
    }

    fn abort(&self) -> Result<Vec<Statement>, Fallback> {
        let args = self.value("showerror")?.into_iter().collect();
        Ok(vec![self.call("__cfabort", args)])
    }

    /// `fname({ key: value, ... })` over the attributes in source order, each
    /// value being the expression `rule(key, raw)` gives (the text of an attribute
    /// value as an expression). `None` if any of them does not parse, so the
    /// lowering reports it as it always did.
    fn struct_call(&self, fname: &str, rule: impl Fn(&str, &str) -> String) -> Result<Vec<Statement>, Fallback> {
        let mut pairs = Vec::new();
        for k in &self.order {
            let raw = self.attrs.get(k).cloned().unwrap_or_default();
            let v = self.t.expression(&rule(k, &raw), self.start)?;
            pairs.push((self.string(k), v));
        }
        let s = Expression::Struct(Struct { pairs, ordered: false, location: self.loc });
        Ok(vec![self.call(fname, vec![s])])
    }

    fn fmt(&self, k: &str, raw: &str) -> String {
        tp::format_attr_value(raw, self.quoted.contains(k))
    }

    fn truthy(raw: &str) -> bool {
        matches!(raw.to_lowercase().as_str(), "true" | "yes")
    }

    fn falsy(raw: &str) -> bool {
        matches!(raw.to_lowercase().as_str(), "false" | "no")
    }

    fn setting(&self) -> Result<Vec<Statement>, Fallback> {
        self.struct_call("__cfsetting", |k, v| {
            if Self::truthy(v) {
                "true".into()
            } else if Self::falsy(v) {
                "false".into()
            } else if v.parse::<f64>().is_ok() {
                v.to_string()
            } else {
                self.fmt(k, v)
            }
        })
    }

    fn flush(&self) -> Result<Vec<Statement>, Fallback> {
        self.struct_call("__cfflush", |k, v| {
            if v.trim().parse::<f64>().is_ok() { v.trim().to_string() } else { self.fmt(k, v) }
        })
    }

    fn header(&self) -> Result<Vec<Statement>, Fallback> {
        self.struct_call("__cfheader", |k, v| {
            if v.trim().parse::<f64>().is_ok() { v.trim().to_string() } else { self.fmt(k, v) }
        })
    }

    fn location_tag(&self) -> Result<Vec<Statement>, Fallback> {
        self.struct_call("__cflocation", |k, v| {
            let raw = v.trim();
            if raw.parse::<f64>().is_ok() {
                raw.to_string()
            } else if Self::truthy(raw) {
                "true".into()
            } else if Self::falsy(raw) {
                "false".into()
            } else {
                self.fmt(k, v)
            }
        })
    }

    fn content(&self) -> Result<Vec<Statement>, Fallback> {
        self.struct_call("__cfcontent", |k, v| {
            let val = tp::strip_hashes(v);
            if k == "reset" {
                if v.contains('#') {
                    self.fmt(k, v)
                } else if Self::truthy(&val) {
                    "true".into()
                } else {
                    "false".into()
                }
            } else if k == "variable" {
                val
            } else {
                self.fmt(k, v)
            }
        })
    }

    fn cookie(&self) -> Result<Vec<Statement>, Fallback> {
        self.struct_call("__cfcookie", |k, v| {
            if k == "secure" || k == "httponly" {
                if v.contains('#') {
                    self.fmt(k, v)
                } else if Self::truthy(v) {
                    "true".into()
                } else {
                    "false".into()
                }
            } else if v.parse::<f64>().is_ok() {
                v.to_string()
            } else {
                self.fmt(k, v)
            }
        })
    }

    fn application(&self) -> Result<Vec<Statement>, Fallback> {
        self.struct_call("__cfapplication", |k, v| {
            if !v.contains('#') && Self::truthy(v) {
                "true".into()
            } else if !v.contains('#') && Self::falsy(v) {
                "false".into()
            } else if !v.contains('#') && v.parse::<f64>().is_ok() {
                v.to_string()
            } else {
                self.fmt(k, v)
            }
        })
    }

    /// Every value read as an attribute expression: log, cache, admin, dbinfo.
    fn plain_struct(&self, fname: &str) -> Result<Vec<Statement>, Fallback> {
        self.struct_call(fname, |k, v| self.fmt(k, v))
    }

    fn sleep(&self) -> Result<Vec<Statement>, Fallback> {
        let raw = self.attrs.get("time").cloned().unwrap_or_else(|| "0".to_string());
        let text = tp::format_attr_value(&raw, self.quoted.contains("time"));
        let e = self.t.expression(&text, self.start)?;
        Ok(vec![self.call("sleep", vec![e])])
    }

    fn include(&self) -> Result<Vec<Statement>, Fallback> {
        let template = self.attrs.get("template").cloned().unwrap_or_default();
        // Written as the script `include "<template>";` was: a double-quoted
        // literal, so `#expr#` in the path interpolates.
        let path = self.t.expression(&format!("\"{template}\""), self.start)?;
        Ok(vec![Statement::Include(Include { path, location: self.loc })])
    }

    fn throw(&self) -> Result<Vec<Statement>, Fallback> {
        let has_object = self.attrs.contains_key("object");
        let dflt = |k: &str| -> &'static str {
            match (k, has_object) {
                ("message", false) => "An error occurred",
                ("type", false) => "application",
                _ => "",
            }
        };
        let mut args = Vec::new();
        for k in ["message", "type", "detail", "errorcode", "extendedinfo", "object"] {
            if k == "object" && !has_object {
                args.push(self.string(""));
                continue;
            }
            args.push(match self.value(k)? {
                Some(e) => e,
                None => self.string(dflt(k)),
            });
        }
        Ok(vec![self.call("throw", args)])
    }

    /// `<cfthread action="join|terminate">`. `run` has a body and is built by
    /// the wrapper path; a `run` that reaches here has none and does nothing.
    /// Any other action throws when it runs, as it always did.
    fn thread(&self) -> Result<Vec<Statement>, Fallback> {
        let action = self.attrs.get("action").cloned().unwrap_or_else(|| "run".to_string()).to_lowercase();
        match action.as_str() {
            "join" => {
                let timeout = self.attrs.get("timeout").cloned().unwrap_or_else(|| "0".to_string());
                let timeout = self.t.expression(&timeout, self.start)?;
                let name = match self.value("name")? {
                    Some(n) => n,
                    None => self.string(""),
                };
                Ok(vec![self.call("__cfthread_join", vec![name, timeout])])
            }
            "terminate" => {
                // No `name` is an error (Lucee 7.1.2), not a thread called thread1.
                if !self.attrs.contains_key("name") {
                    return self.emit(
                        None,
                        "throw(\"Attribute [name] for tag [thread] is required if attribute action has the value [terminate]\")",
                    );
                }
                let name = self.value("name")?.unwrap();
                Ok(vec![self.call("__cfthread_terminate", vec![name])])
            }
            "run" => Ok(Vec::new()),
            other => self.emit(None, &format!("throw(\"cfthread action='{}' is not supported.\")", tp::escape_for_string_literal(other))),
        }
    }

    /// The tag's own name (`cfhttp`), for error messages.
    fn tag_name(&self) -> String {
        self.t.chars[self.start + 1..].iter().take_while(|c| c.is_alphanumeric() || **c == '_').collect::<String>().to_lowercase()
    }

    /// `target` parsed and checked as something a value can be assigned to. The
    /// one wording for every tag that stores a result in a variable.
    fn assign_target(&self, attr: &str, target: &str) -> Result<Expression, Fallback> {
        let expr = self.t.expression(target, self.start)?;
        if Parser::assign_target_of(&expr).is_none() {
            return fb(format!(
                "Parse error [line {}, col {}]: <{}>: {attr}=\"{}\" is not a variable",
                self.loc.start.line,
                self.loc.start.column,
                self.tag_name(),
                target.trim()
            ));
        }
        Ok(expr)
    }

    /// `target = value` as a statement.
    fn assign(&self, target: Expression, value: Expression) -> Statement {
        Statement::Expression(ExpressionStatement {
            expr: Expression::BinaryOp(Box::new(BinaryOp {
                left: Box::new(target),
                operator: BinaryOpType::Assign,
                right: Box::new(value),
                location: self.loc,
            })),
            location: self.loc,
        })
    }

    /// Store `value` in the variable the attribute `attr` names: a variable
    /// (`r`, `local.r`, `parts['k']`), a function-local declaration (`var r`, kept
    /// from the older lowering), or a name built at run time (`r_#i#`, `#n#`,
    /// `parts.#key#`), which is evaluated and assigned by name.
    fn store(&self, attr: &str, target: &str, value: Expression) -> Result<Statement, Fallback> {
        let t = target.trim();
        if t.contains('#') {
            let name = self.interpolated(t)?;
            return Ok(self.call("setVariable", vec![name, value]));
        }
        if let Some(name) = t.strip_prefix("var").filter(|r| r.starts_with(char::is_whitespace)).map(str::trim) {
            let simple = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$') && !name.starts_with(|c: char| c.is_ascii_digit());
            if simple {
                return Ok(Statement::Var(Var { name: name.to_string(), value: Some(value), location: self.loc }));
            }
        }
        Ok(self.assign(self.assign_target(attr, t)?, value))
    }

    /// The statement `target = call` (or just `call`), both given as CFML text.
    /// A call or target that does not parse, or a target that is not assignable,
    /// is the tag's error.
    fn emit(&self, target: Option<&str>, call: &str) -> Result<Vec<Statement>, Fallback> {
        self.emit_attr("variable", target, call)
    }

    /// `emit`, naming the attribute `target` came from in the error.
    fn emit_attr(&self, attr: &str, target: Option<&str>, call: &str) -> Result<Vec<Statement>, Fallback> {
        let call = self.t.expression(call, self.start)?;
        Ok(vec![match target {
            None => Statement::Expression(ExpressionStatement { expr: call, location: self.loc }),
            Some(t) => self.store(attr, t, call)?,
        }])
    }

    /// `{ k: v, ... }` over the attributes `keep` accepts: a boolean word, a
    /// number or an interpolated value.
    fn literal_struct(&self, keep: impl Fn(&str) -> bool) -> String {
        let mut parts = Vec::new();
        for k in &self.order {
            if !keep(k) {
                continue;
            }
            let raw = self.attrs.get(k).cloned().unwrap_or_default();
            let t = raw.trim();
            let v = if Self::truthy(t) {
                "true".to_string()
            } else if Self::falsy(t) {
                "false".to_string()
            } else if t.parse::<f64>().is_ok() {
                t.to_string()
            } else {
                self.fmt(k, &raw)
            };
            parts.push(format!("{}: {}", tp::format_attr_key(k), v));
        }
        format!("{{ {} }}", parts.join(", "))
    }

    fn zip_param(&self) -> Result<Vec<Statement>, Fallback> {
        let s = self.literal_struct(|_| true);
        self.emit(None, &format!("arrayAppend(__cfzip_params, {s})"))
    }

    fn image(&self) -> Result<Vec<Statement>, Fallback> {
        let action = self.attrs.get("action").map(|s| s.to_lowercase()).unwrap_or_else(|| "read".to_string());
        if action == "writetobrowser" {
            let src = self.attrs.get("source").cloned().unwrap_or_default();
            let src = self.fmt("source", &src);
            let fmt = self.attrs.get("format").cloned().unwrap_or_else(|| "png".to_string()).to_lowercase();
            return self.emit(
                None,
                &format!("writeOutput('<img src=\"data:image/{fmt};base64,' & toBase64(imageGetBlob({src}, \"{fmt}\")) & '\" />')"),
            );
        }
        let call = format!("cfimage({})", self.literal_struct(|_| true));
        let (attr, target) = match (action == "info", self.attrs.get("structname")) {
            (true, Some(t)) => ("structname", Some(t)),
            _ => ("name", self.attrs.get("name")),
        };
        self.emit_attr(attr, target.map(|s| s.as_str()), &call)
    }

    /// `name = cfdirectory({...})`, or the bare call without `name`.
    fn directory(&self) -> Result<Vec<Statement>, Fallback> {
        let mut pairs = Vec::new();
        for k in &self.order {
            if k == "name" {
                continue;
            }
            let raw = self.attrs.get(k).cloned().unwrap_or_default();
            let t = raw.trim();
            let text = if Self::truthy(t) {
                "true".to_string()
            } else if Self::falsy(t) {
                "false".to_string()
            } else if t.parse::<f64>().is_ok() {
                t.to_string()
            } else {
                self.fmt(k, &raw)
            };
            let v = self.t.expression(&text, self.start)?;
            pairs.push((self.string(k), v));
        }
        let call = Expression::FunctionCall(Box::new(FunctionCall {
            name: Box::new(self.ident("cfdirectory")),
            arguments: vec![Expression::Struct(Struct { pairs, ordered: false, location: self.loc })],
            location: self.loc,
        }));
        let Some(name) = self.attrs.get("name") else {
            return Ok(vec![Statement::Expression(ExpressionStatement { expr: call, location: self.loc })]);
        };
        Ok(vec![self.store("name", name, call)?])
    }

    /// `writeDump(var=..., attr=...)`: every attribute rides as a named argument.
    fn dump(&self) -> Result<Vec<Statement>, Fallback> {
        let named = |k: &str, v: Expression| {
            Expression::NamedArgument(Box::new(NamedArgument { name: k.to_string(), value: Box::new(v), location: self.loc }))
        };
        let var = match self.value("var")? {
            Some(e) => e,
            None => self.string(""),
        };
        let mut args = vec![named("var", var)];
        for k in &self.order {
            if k == "var" {
                continue;
            }
            if let Some(v) = self.value(k)? {
                args.push(named(k, v));
            }
        }
        Ok(vec![self.call("writeDump", args)])
    }

    fn param(&self) -> Result<Vec<Statement>, Fallback> {
        let name = self.attrs.get("name").cloned().unwrap_or_default();
        let clean = tp::strip_hashes(&tp::unwrap_quoted_name(&name));
        let target_expr = self.assign_target("name", &clean)?;
        let default = match self.value("default")? {
            Some(e) => e,
            None => self.string(""),
        };
        let mut out = vec![Statement::If(Box::new(If {
            condition: Expression::FunctionCall(Box::new(FunctionCall {
                name: Box::new(self.ident("isNull")),
                arguments: vec![target_expr.clone()],
                location: self.loc,
            })),
            then_branch: vec![Statement::Expression(ExpressionStatement {
                expr: Expression::BinaryOp(Box::new(BinaryOp {
                    left: Box::new(target_expr.clone()),
                    operator: BinaryOpType::Assign,
                    right: Box::new(default),
                    location: self.loc,
                })),
                location: self.loc,
            })],
            else_if: Vec::new(),
            else_branch: None,
            else_location: None,
            location: self.loc,
            generated: true,
        }))];
        // `type` (with min / max / pattern) is validated; any other type is a no-op.
        if let Some(ty) = self.attrs.get("type") {
            let ty = ty.to_lowercase();
            if !ty.is_empty() && ty != "any" {
                let bound = |k: &str| -> Result<Expression, Fallback> {
                    match self.attrs.get(k).map(|s| tp::strip_hashes(s)).filter(|s| !s.is_empty()) {
                        Some(text) => self.t.expression(&text, self.start),
                        None => Ok(self.string("")),
                    }
                };
                let pattern = self.interpolated(&self.attrs.get("pattern").cloned().unwrap_or_default())?;
                out.push(self.call(
                    "__cfparam_validate",
                    vec![
                        target_expr,
                        self.interpolated(&ty)?,
                        self.string(&clean),
                        bound("min")?,
                        bound("max")?,
                        pattern,
                    ],
                ));
            }
        }
        Ok(out)
    }
}
