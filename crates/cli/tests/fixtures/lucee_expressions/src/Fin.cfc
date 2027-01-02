component {
    function f1(a, boom) {
        try {
            foo(boom);
        } catch (any e) {
            foo(0);
        } finally {
            var w = a ? 1 : 2;
        }
    }
    function f2(a, boom) {
        try {
            foo(boom);
        } finally {
            var w = a ? 1 : 2;
        }
    }
    function f3(a, boom) {
        try {
            var x = a ? 1 : 2;
            foo(boom);
        } catch (any e) {
            foo(0);
        } finally {
            foo(0);
        }
    }
    function f4(a, boom) {
        try {
            return a ? 1 : 2;
        } finally {
            foo(0);
        }
    }
    function f5(a, boom) {
        try {
            foo(boom);
        } catch (any e) {
            var y = a ? 1 : 2;
        } finally {
            foo(0);
        }
    }
    function f6(a, boom) {
        try {
            foo(boom);
            return 1;
        } catch (any e) {
            return 2;
        } finally {
            var w = a ? 1 : 2;
        }
    }
    function foo(boom) { if (boom) { throw(type = "x", message = "boom"); } return 1; }
}
