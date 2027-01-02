//! VM-intercepted output builtins — writeOutput/echo/writeDump and friends, which must reach `output_buffer` rather than the builtin's stdout path.
//!
//! Extracted from `call_function`, which had grown to ~7,500 lines because the documented
//! way to add a VM-intercepted builtin was to append another `if name_lower == "…"` branch
//! and nothing ever moved one out (see `PERFORMANCE_ROADMAP.md` Part -1).
//!
//! Returns `Option<CfmlResult>`: `Some` when this domain handled the call, `None` to fall
//! through. `handles()` lives next to the implementations so the two cannot drift, and the
//! source-scanning guard in `tests/intercept_declaration_guard.rs` still sees these names,
//! so moving code here cannot silently drop an interception.

use super::*;

/// Names this module handles.
#[inline]
pub(crate) fn handles(name_lower: &str) -> bool {
    matches!(name_lower, "writeoutput" | "echo" | "__writetext" | "writedump" | "dump" | "cfdump" | "__cfflush" | "isflushed")
}

impl CfmlVirtualMachine {
    /// Bodies moved verbatim, so `?` and the original `return Ok(..)` still work.
    /// Bodies moved VERBATIM: `args` stays an owned `Vec` as in the original scope, so
    /// `?`, `return Ok(..)`, `&args` and `args.into_iter()` all still work. The caller
    /// checks [`handles`] first, so `args` only moves when this domain consumes it.
    pub(crate) fn dispatch_output(
        &mut self,
        name_lower: &str,
        args: Vec<CfmlValue>,
    ) -> CfmlResult {
            // so output goes to output_buffer (not stdout via the builtin fn)
            if name_lower == "writeoutput" || name_lower == "echo" {
                // Lucee parity: writeOutput/echo of a complex value throws a
                // catchable `expression` error rather than dumping it.
                for arg in &args {
                    let s = arg.to_string_strict().map_err(|e| self.wrap_error(e))?;
                    cfml_common::utf16::push_joined(&mut self.output_buffer, &s);
                }
                // <cfflush interval="N"> — ship the buffer once it passes N.
                self.check_auto_flush().map_err(|e| self.wrap_error(e))?;
                return Ok(CfmlValue::Null);
            }

            // isFlushed() — true once a <cfflush> has committed the response.
            //
            // Lucee's IsFlushed is `pc.getHttpServletResponse().isCommitted()`,
            // i.e. exactly the flag that decides whether cfheader/cfcontent/
            // cflocation still work. (BoxLang has no equivalent.) Outside a
            // streaming web response nothing is ever committed, so this is
            // false under the CLI — where those tags do keep working.
            if name_lower == "isflushed" {
                return Ok(CfmlValue::Bool(self.response_flushed));
            }

            // <cfflush> / <cfflush interval="N"> / cfflush(interval=N)
            //
            // `interval` configures auto-flushing for the rest of the request
            // (Lucee: `setBufferConfig(interval, autoFlush=true)`); a bare
            // cfflush pushes the root buffer once. `throwonerror` (Lucee-only,
            // default true) decides whether a transport failure surfaces.
            if name_lower == "__cfflush" {
                let opts = match args.first() {
                    Some(CfmlValue::Struct(o)) => Some(o),
                    _ => None,
                };
                let lookup = |key: &str| -> Option<CfmlValue> {
                    opts.and_then(|o| {
                        o.data_get(key)
                    })
                };

                // Lucee defaults throwonerror to true.
                let throw_on_error = lookup("throwonerror")
                    .map(|v| v.is_true())
                    .unwrap_or(true);

                let outcome = match lookup("interval") {
                    Some(v) => {
                        // Lucee casts the attribute to a double before the tag
                        // body runs, so a non-numeric interval is an
                        // `expression` CAST error, raised regardless of
                        // throwonerror (which only covers the flush itself).
                        // Verified against Lucee 7.1:
                        //   interval="abc" → "can't cast [abc] string to a number value"
                        let n = crate::arith_operand(&v).map_err(|e| self.wrap_error(e))?;
                        // A negative or zero interval is NOT an error on Lucee:
                        // `setBufferConfig` stores it and `_check()` then sees
                        // `buffer.length() > interval` as always true, i.e.
                        // flush on every write. Saturating to 0 reproduces that.
                        self.cfflush_set_interval(if n < 0.0 { 0 } else { n as usize })
                    }
                    None => self.cfflush(),
                };

                if let Err(e) = outcome {
                    if throw_on_error {
                        return Err(self.wrap_error(e));
                    }
                }
                return Ok(CfmlValue::Null);
            }

            // __writeText: same as writeOutput but suppressed when enableCFOutputOnly > 0
            if name_lower == "__writetext" {
                if self.enable_cfoutput_only <= 0 {
                    for arg in &args {
                        // §3.5: the copy was pure waste — the text is immediately
                        // pushed into the output buffer and dropped.
                        cfml_common::utf16::push_joined(&mut self.output_buffer, &arg.as_str_cow());
                    }
                    self.check_auto_flush().map_err(|e| self.wrap_error(e))?;
                }
                return Ok(CfmlValue::Null);
            }
            if name_lower == "writedump" || name_lower == "dump" || name_lower == "cfdump" {
                let named = self.pending_dump_named.take();
                // Resolve the value to dump and the options. Named args (when
                // present) take precedence; otherwise fall back to positional
                // (var is the first positional arg).
                let mut opts = dump::DumpOptions::default();
                let mut var: Option<CfmlValue> = None;
                let mut output: Option<String> = None;
                let mut abort_after = false;
                if let Some(pairs) = &named {
                    for (k, v) in pairs {
                        match k.to_lowercase().as_str() {
                            "var" => var = Some(v.clone()),
                            "label" => opts.label = Some(v.as_string()),
                            "expand" => opts.expand = v.is_true(),
                            "top" => {
                                let n = v.as_string().parse::<i64>().unwrap_or(0);
                                if n > 0 {
                                    opts.top = Some(n as usize);
                                }
                            }
                            "output" => output = Some(v.as_string()),
                            "abort" => abort_after = v.is_true(),
                            _ => {}
                        }
                    }
                }
                let value = var.or_else(|| args.into_iter().next()).unwrap_or(CfmlValue::Null);
                // output="console" sends a plain-text dump to the server console
                // (stdout), leaving the page / HTTP response untouched (issue #207
                // — Lucee/ACF parity). TestBox/ColdBox use this for non-fatal
                // diagnostics; routing it into the response polluted reporter output.
                if output
                    .as_deref()
                    .map(|o| o.eq_ignore_ascii_case("console"))
                    .unwrap_or(false)
                {
                    let rendered = dump::render(&value, &opts, false, false);
                    print!("{}", rendered);
                    use std::io::Write;
                    let _ = std::io::stdout().flush();
                    return self.finish_dump(abort_after);
                }
                // `output="<path>"` writes the dump to a FILE and keeps the
                // response clean. Lucee uses the plain-text rendering (the same
                // one `output="console"` emits), APPENDS to an existing file, and
                // resolves the path the way ExpandPath does — leading slash =
                // web root, otherwise relative to the calling template (all
                // probed on 7.0.4). A missing parent directory is an
                // `application` error with Lucee's wording, not a silent skip.
                if let Some(path) = output
                    .as_deref()
                    .filter(|o| !o.is_empty() && !o.eq_ignore_ascii_case("browser"))
                {
                    self.host_write_guard("writeDump(output=)")?;
                    let resolved = self.resolve_template_relative(path, false);
                    let target = std::path::Path::new(&resolved);
                    match target.parent() {
                        Some(dir) if !dir.as_os_str().is_empty() && !dir.is_dir() => {
                            return Err(CfmlError::new(
                                format!(
                                    "Parent directory for [{}] doesn't exist",
                                    target.display()
                                ),
                                CfmlErrorType::Application,
                            ));
                        }
                        _ => {}
                    }
                    let rendered = dump::render(&value, &opts, false, false);
                    use std::io::Write;
                    let appended = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(target)
                        .and_then(|mut f| f.write_all(cfml_common::utf16::lossy_java(&rendered).as_bytes()));
                    if let Err(e) = appended {
                        return Err(CfmlError::new(
                            format!("cannot write dump to [{}]: {}", target.display(), e),
                            CfmlErrorType::Application,
                        ));
                    }
                    return self.finish_dump(abort_after);
                }
                let include_assets = self.web_context && !self.dump_assets_emitted;
                let rendered = dump::render(&value, &opts, self.web_context, include_assets);
                if include_assets {
                    self.dump_assets_emitted = true;
                }
                cfml_common::utf16::push_joined(&mut self.output_buffer, &rendered);
                return self.finish_dump(abort_after);
            }


        // Fell out of every branch — exactly what the original `if` chain did.
        // The caller turns this into fall-through; it is never seen by CFML.
        Err(intercepts_common::unhandled())
    }
}

impl CfmlVirtualMachine {
    /// `System.exit(code)`: end the whole process at once, as the JVM does in Lucee
    /// (no `catch`, `finally`, `onError` or `onRequestEnd` runs). Only a one-shot CLI script run may do
    /// this; under `--serve` a request must never be able to stop the server, so it is a security error.
    ///
    /// Output: the ROOT buffer is written to stdout first (see `take_exit_output`, which also adds
    /// `cfhtmlhead`/`cfhtmlbody` content and `cfprocessingdirective` text). Text held by an inner
    /// `savecontent`/`cfsilent`/custom-tag capture is discarded, as it was never going to reach the
    /// response. Code on another thread (`cfthread`, `runAsync`, a scheduled task) runs on a child
    /// VM: the parent VM's unflushed root output is not reachable from there and is lost, as is the
    /// child's own captured output.
    /// The `int` status Lucee 7.1.2 would pass to `System.exit(int)`, measured on a real server:
    /// a boolean is 1/0, a number (or a numeric string, surrounding blanks allowed) is truncated
    /// toward zero, and anything else has no `exit(...)` overload to call, which is an error
    /// ("No matching method for java.lang.System.exit(string) found"), as is a call with no
    /// argument. A null raises `IllegalArgumentException`. The status is then masked to its low 8
    /// bits by the caller.
    fn system_exit_status(arg: Option<&CfmlValue>) -> Result<i32, CfmlError> {
        let no_match = |ty: &str| {
            CfmlError::new(
                format!("No matching method for java.lang.System.exit({ty}) found"),
                CfmlErrorType::Expression,
            )
        };
        match arg {
            None => Err(no_match("")),
            Some(CfmlValue::Bool(b)) => Ok(*b as i32),
            // `as i32` saturates, as a Java double-to-int cast does.
            Some(CfmlValue::Int(i)) => Ok((*i).clamp(i32::MIN as i64, i32::MAX as i64) as i32),
            Some(CfmlValue::Double(d)) => Ok(*d as i32),
            Some(CfmlValue::String(s)) => match s.trim().parse::<f64>() {
                Ok(d) if d.is_finite() => Ok(d as i32),
                _ => Err(no_match("string")),
            },
            Some(CfmlValue::Null) => Err(CfmlError::new(
                "java.lang.IllegalArgumentException".to_string(),
                CfmlErrorType::Custom("java.lang.IllegalArgumentException".to_string()),
            )),
            Some(other) => Err(no_match(&other.type_name().to_lowercase())),
        }
    }

    pub(crate) fn java_system_exit(&mut self, args: Vec<CfmlValue>) -> CfmlResult {
        if !cfml_common::host_policy::is_cli_script_mode() {
            return Err(CfmlError::new(
                "System.exit is only available in a one-shot CLI run (a script file, -c, a bundled CLI app or --repl), not in a server or an MCP stdio process".to_string(),
                CfmlErrorType::Custom("security".to_string()),
            ));
        }
        let code = Self::system_exit_status(args.first())?;
        let root = self.take_exit_output();
        {
            use std::io::Write;
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(root.as_bytes());
            let _ = out.flush();
        }
        // What the normal end of a CLI run finishes (buffered logs, upload temp files): the host's job.
        cfml_common::host_policy::run_exit_finalizer();
        // Keep the low 8 bits, as a POSIX exit status does, so every platform reports the same value.
        std::process::exit(code & 0xff)
    }
}
