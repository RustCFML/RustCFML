component {
    function m1(a, b, c) {
        var x = a
            ? b
            : c;
        return x;
    }
    function m2(a, b) {
        return foo(
            a && b,
            a || b
        );
    }
    function foo(x, y) { return x && y; }
    // the condition of an else if starts on the line after the "else if (": its branches are reported on the line of the else if
    function m3(a, b) {
        if (a == 1) {
            return 1;
        } else if (
            a == 2 &&
            (b ? true : false)
        ) {
            return 2;
        }
        return 0;
    }
    // the brackets of an operand are part of it, with a comment after the opening bracket or not; a quote in the comment keeps them out
    function m4(a, b) {
        return (a == 1) || (
            // is b set?
            b == 2 && a == 3
        );
    }
    function m5(a, b) {
        return a == 1 || (
            // it's b
            b == 2
        );
    }
}
