<cfscript>
suiteBegin("otelTraceContext()");

// The CLI test runner has no OTLP exporter, so tracing is off here: the
// function must say so instead of throwing or returning nothing.
ctx = otelTraceContext();
assertTrue("returns a struct", isStruct(ctx));
assertTrue("has an enabled flag", structKeyExists(ctx, "enabled"));
assertFalse("enabled is false when tracing is not configured", ctx.enabled);

// A cfthread body gets the same answer (no context to inherit when tracing is off).
thread name="otelCtxProbe" {
    thread.enabled = otelTraceContext().enabled;
}
thread action="join" name="otelCtxProbe";
assertFalse("cfthread body reports tracing off too", cfthread.otelCtxProbe.enabled);

suiteEnd();
</cfscript>
