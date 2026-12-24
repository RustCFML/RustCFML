component {

    // The body runs before the test: it runs once for n = 1 and three times for n = 3 (4 iterations over the two calls).
    function count(required numeric n) {
        var i = 0;
        do {
            i++;
        } while (i < n);
        return i;
    }

    // Never reached when go is false: the body is not entered.
    function maybe(required boolean go) {
        var i = 0;
        if (go) {
            do {
                i += 2;
            } while (i < 5);
        }
        return i;
    }

}
