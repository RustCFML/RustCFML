<cfscript>
suiteBegin("otelTraceContext(): a function the application defines wins");

// otelTraceContext() is a RustCFML built-in; Lucee has none. Code that already
// defines something with that name must keep getting its own function, so adding
// the built-in does not change it. (The built-in itself is covered by
// test_otel_trace_context.cfm.)
probe = new observe.OtelUdfProbe();
assert("a component method called bare from inside the component", probe.callsBare().from, "method");
assert("the same method called as a member", probe.otelTraceContext().from, "method");

suiteEnd();
</cfscript>
