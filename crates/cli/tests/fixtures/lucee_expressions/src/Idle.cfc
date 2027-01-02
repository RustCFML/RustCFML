component {
    // Never called by the tests: its lines and decisions are asked for with 0 hits.
    function idle(a, b) {
        if (a) {
            return b ? 1 : 2;
        }
        return a && b;
    }
}
