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
        let current = self
            .observer
            .as_ref()
            .and_then(|o| o.current_span_id())
            .or_else(|| t.spawn_span_id.clone())
            .unwrap_or_else(|| t.span_id.clone());
        Some(TraceContext { spawn_span_id: Some(current), ..t.clone() })
    }

    pub(crate) fn otel_trace_context_value(&self) -> CfmlValue {
        let mut s = ValueMap::default();
        match &self.otel_trace {
            Some(t) => {
                let current = self
                    .observer
                    .as_ref()
                    .and_then(|o| o.current_span_id())
                    .or_else(|| t.spawn_span_id.clone())
                    .unwrap_or_else(|| t.span_id.clone());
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
