component {
    // Each function has one expression with a branch and nothing else that looks like one: the probes of the Java agent are
    // put by function, from the lines where the source has such an expression, so these check that the jumps of the other
    // lines of the statement (and of the statements around it) are counted too.
    function s1(a, b) {
        if (a == 1) {
            return 1;
        } else if (a == 2) {
            return 2;
        } else if (b
            ? true
            : false) {
            return 3;
        }
        return 0;
    }
    function s2(a, b) {
        if (a == 1
            && b == 2) {
            return 1;
        }
        return 0;
    }
    function s3(a, b) {
        return arrayMap([a, b], function(v) {
            return v
                ? 1
                : 2;
        });
    }
    function s4(a, b) {
        var x = a >
            b ? 1 : 2;
        return x;
    }
    function s5(a, b) {
        var x = foo(a,
            b,
            a == 1 || b == 1);
        for (var i = 1; i <= 2; i++) {
            x += i;
        }
        return x;
    }
    function foo(a, b, c) { return c; }
}
