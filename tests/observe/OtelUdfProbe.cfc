component {
    function otelTraceContext() {
        return { from: "method" };
    }

    function callsBare() {
        return otelTraceContext();
    }
}
