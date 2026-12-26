//! `otelTraceContext()` — the request's OpenTelemetry root context as CFML data.
//!
//! The engine spans the request, its queries and its functions itself. Code that
//! reports its own spans (an APM facade, an extension) needs to hang them under
//! that request span, or each one starts a trace of its own. The CLI records the
//! root span's ids here when it opens it; this function hands them out.
//!
//! Returns `{ enabled: false }` when tracing is off, so a caller can use it as
//! the "is tracing on" test.
//!
//! | key | value |
//! |---|---|
//! | `enabled` | `true` |
//! | `traceId` | 32 lowercase hex characters |
//! | `spanId` | 16 lowercase hex characters, the request root span (stable for the whole request) |
//! | `currentSpanId` | the span a new child should hang under right now: the innermost open engine span, or `spanId` when none is open |
//! | `sampled` | whether the trace is being recorded |
//! | `traceparent` | W3C `traceparent` for `currentSpanId` |
//!
//! A `cfthread` body sees the request's trace, with `currentSpanId` fixed to the
//! span that was current where the thread was spawned.

use super::*;

/// The identifiers of the request's root span.
#[derive(Debug, Clone)]
pub struct TraceContext {
    pub trace_id: String,
    pub span_id: String,
    pub sampled: bool,
    /// Set on a `cfthread`'s VM: the span that was current when it was spawned.
    /// The thread has no span stack of its own, so this is what it reports.
    pub spawn_span_id: Option<String>,
}

/// Names this module handles.
#[inline]
pub(crate) fn handles(name_lower: &str) -> bool {
    name_lower == "oteltracecontext"
}

impl CfmlVirtualMachine {
    /// Record the request's root span (called by the CLI once it is open).
    pub fn set_otel_trace_context(&mut self, trace_id: String, span_id: String, sampled: bool) {
        self.otel_trace = Some(TraceContext { trace_id, span_id, sampled, spawn_span_id: None });
    }

    /// The context a `cfthread` spawned right now should start with.
    pub(crate) fn otel_trace_for_spawn(&self) -> Option<TraceContext> {
        let t = self.otel_trace.as_ref()?;
        Some(TraceContext { spawn_span_id: Some(self.current_span_id_of(t)), ..t.clone() })
    }

    /// The innermost open engine span's id, when an observer keeps a span stack.
    /// The `observer` field only exists with the `observability` feature (the
    /// wasm targets build without it), so without it there is no engine span.
    #[cfg(feature = "observability")]
    fn engine_current_span_id(&self) -> Option<String> {
        self.observer.as_ref().and_then(|o| o.current_span_id())
    }

    #[cfg(not(feature = "observability"))]
    fn engine_current_span_id(&self) -> Option<String> {
        None
    }

    /// Where a new child span should hang: the innermost open engine span, else
    /// the span a `cfthread` was spawned under, else the request root.
    fn current_span_id_of(&self, t: &TraceContext) -> String {
        self.engine_current_span_id()
            .or_else(|| t.spawn_span_id.clone())
            .unwrap_or_else(|| t.span_id.clone())
    }

    /// A function the application defined under this name, which must win over
    /// the built-in so adding the built-in does not change existing code: a
    /// component method of the calling component (called bare from inside it),
    /// or a function in the global user-function table.
    pub(crate) fn user_defined_otel_trace_context(
        &self,
        parent_locals: &ValueMap,
    ) -> Option<Arc<BytecodeFunction>> {
        self.user_defined_override(parent_locals, "oteltracecontext")
    }

    /// The function the application defines under `name_lower` (a component
    /// method of the caller, or a global user function), which wins over a
    /// built-in of the same name.
    pub(crate) fn user_defined_override(
        &self,
        parent_locals: &ValueMap,
        name_lower: &str,
    ) -> Option<Arc<BytecodeFunction>> {
        if let Some(CfmlValue::Struct(vars)) = parent_locals.get("__variables") {
            if let Some(CfmlValue::Function(f)) = vars.get_ci(name_lower) {
                if let cfml_common::dynamic::CfmlClosureBody::Expression(body) = &f.body {
                    if let CfmlValue::Int(idx) = body.as_ref() {
                        if let Some(user_func) = self.resolve_fn(*idx) {
                            return Some(user_func);
                        }
                    }
                }
            }
        }
        self.user_fn_lookup_ci(name_lower).map(|(_, f)| f.clone())
    }

    pub(crate) fn otel_trace_context_value(&self) -> CfmlValue {
        let mut s = ValueMap::default();
        match &self.otel_trace {
            Some(t) => {
                let current = self.current_span_id_of(t);
                s.insert("enabled".to_string(), CfmlValue::Bool(true));
                s.insert("traceId".to_string(), CfmlValue::string(t.trace_id.clone()));
                s.insert("spanId".to_string(), CfmlValue::string(t.span_id.clone()));
                s.insert("currentSpanId".to_string(), CfmlValue::string(current.clone()));
                s.insert("sampled".to_string(), CfmlValue::Bool(t.sampled));
                s.insert(
                    "traceparent".to_string(),
                    CfmlValue::string(format!(
                        "00-{}-{}-{}",
                        t.trace_id,
                        current,
                        if t.sampled { "01" } else { "00" }
                    )),
                );
            }
            None => {
                s.insert("enabled".to_string(), CfmlValue::Bool(false));
            }
        }
        CfmlValue::strukt(s)
    }
}

#[cfg(all(test, feature = "observability"))]
mod tests {
    use super::*;
    use crate::observe::{Interest, VmObserver};
    use std::sync::Mutex;

    /// An observer whose "innermost open span" the test sets directly.
    struct FakeSpans(Mutex<Option<String>>);
    impl VmObserver for FakeSpans {
        fn interest(&self) -> Interest {
            Interest::NONE
        }
        fn current_span_id(&self) -> Option<String> {
            self.0.lock().unwrap().clone()
        }
    }

    const TRACE: &str = "0af7651916cd43dd8448eb211c80319c";
    const ROOT: &str = "b7ad6b7169203331";
    const INNER: &str = "00f067aa0ba902b7";

    fn vm() -> CfmlVirtualMachine {
        CfmlVirtualMachine::new(BytecodeProgram::default())
    }

    fn get(v: &CfmlValue, key: &str) -> CfmlValue {
        match v {
            CfmlValue::Struct(s) => s.get_ci(key).unwrap_or(CfmlValue::Null),
            _ => panic!("not a struct"),
        }
    }

    #[test]
    fn disabled_without_a_trace() {
        let v = vm().otel_trace_context_value();
        assert!(matches!(get(&v, "enabled"), CfmlValue::Bool(false)));
        assert!(matches!(get(&v, "traceId"), CfmlValue::Null));
        assert!(vm().otel_trace_for_spawn().is_none());
    }

    #[test]
    fn enabled_reports_the_root_when_no_engine_span_is_open() {
        let mut vm = vm();
        vm.set_otel_trace_context(TRACE.into(), ROOT.into(), true);
        let v = vm.otel_trace_context_value();
        assert!(matches!(get(&v, "enabled"), CfmlValue::Bool(true)));
        assert_eq!(get(&v, "traceId").as_string(), TRACE);
        assert_eq!(get(&v, "spanId").as_string(), ROOT);
        assert_eq!(get(&v, "currentSpanId").as_string(), ROOT);
        assert!(matches!(get(&v, "sampled"), CfmlValue::Bool(true)));
        assert_eq!(get(&v, "traceparent").as_string(), format!("00-{TRACE}-{ROOT}-01"));
        assert_eq!(get(&v, "traceId").as_string().len(), 32);
        assert_eq!(get(&v, "spanId").as_string().len(), 16);
    }

    #[test]
    fn current_span_follows_the_innermost_open_engine_span() {
        let mut vm = vm();
        vm.set_otel_trace_context(TRACE.into(), ROOT.into(), true);
        let spans = Arc::new(FakeSpans(Mutex::new(None)));
        vm.install_observer(spans.clone());

        *spans.0.lock().unwrap() = Some(INNER.to_string());
        let v = vm.otel_trace_context_value();
        assert_eq!(get(&v, "spanId").as_string(), ROOT, "spanId stays the request root");
        assert_eq!(get(&v, "currentSpanId").as_string(), INNER);
        assert_eq!(get(&v, "traceparent").as_string(), format!("00-{TRACE}-{INNER}-01"));

        *spans.0.lock().unwrap() = None;
        let v = vm.otel_trace_context_value();
        assert_eq!(get(&v, "currentSpanId").as_string(), ROOT, "falls back to the root");
    }

    #[test]
    fn unsampled_trace_flags() {
        let mut vm = vm();
        vm.set_otel_trace_context(TRACE.into(), ROOT.into(), false);
        let v = vm.otel_trace_context_value();
        assert!(matches!(get(&v, "sampled"), CfmlValue::Bool(false)));
        assert_eq!(get(&v, "traceparent").as_string(), format!("00-{TRACE}-{ROOT}-00"));
    }

    #[test]
    fn a_spawned_thread_inherits_the_span_current_at_spawn() {
        let mut parent = vm();
        parent.set_otel_trace_context(TRACE.into(), ROOT.into(), true);
        let spans = Arc::new(FakeSpans(Mutex::new(Some(INNER.to_string()))));
        parent.install_observer(spans);
        let seed = parent.otel_trace_for_spawn().expect("a trace to inherit");
        assert_eq!(seed.spawn_span_id.as_deref(), Some(INNER));

        // The thread's VM has no span stack of its own.
        let mut child = vm();
        child.otel_trace = Some(seed);
        let v = child.otel_trace_context_value();
        assert_eq!(get(&v, "traceId").as_string(), TRACE);
        assert_eq!(get(&v, "spanId").as_string(), ROOT);
        assert_eq!(get(&v, "currentSpanId").as_string(), INNER);
        assert_eq!(get(&v, "traceparent").as_string(), format!("00-{TRACE}-{INNER}-01"));
    }
}
