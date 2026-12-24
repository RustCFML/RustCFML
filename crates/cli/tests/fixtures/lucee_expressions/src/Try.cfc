component {
    function t1(a, boom) {
        try {
            foo(boom);
            var x = a ? 1 : 2;
        } catch (any e) {
            foo(0);
        }
    }
    function t2(a, boom) {
        try {
            var x = a ? 1 : 2;
            foo(boom);
        } catch (any e) {
            foo(0);
        }
    }
    function t3(a, boom) {
        try {
            foo(boom);
        } catch (any e) {
            foo(0);
            var y = a ? 1 : 2;
        }
    }
    function t4(a, boom) {
        try {
            foo(boom);
            return a ? 1 : 2;
        } catch (any e) {
            return 0;
        }
    }
    function t5(a, boom) {
        try {
            try {
                foo(boom);
                return a ? 1 : 2;
            } catch (any e) {
                foo(0);
            }
        } catch (any e2) {
            foo(0);
        }
    }
    function t6(a, boom) {
        try {
            foo(boom);
        } catch (X e) {
            var y = a ? 1 : 2;
        } catch (any e2) {
            foo(0);
        }
    }
    function t7(a, boom) {
        try {
            foo(boom);
            if (a) {
                foo(0);
            } else {
                var z = a ?: 3;
            }
        } catch (any e) {
            foo(0);
        }
    }
    function t8(a, boom) {
        try {
            foo(boom);
        } catch (any e) {
            foo(0);
            return e.detail ?: "";
        }
    }
    function t9(a, boom) {
        try {
            var f = function(q) { return q ? 1 : 2; };
            foo(boom);
            return f(a);
        } catch (any e) {
            foo(0);
        }
    }
    function t10(a, boom) {
        try {
            foo(boom);
        } catch (any e) {
            foo(0);
        } finally {
            var w = a ? 1 : 2;
        }
    }
    function t11(a, boom) {
        for (var i = 1; i <= 2; i++) {
            try {
                if (i == 2) { break; }
                var v = a ? 1 : 2;
            } catch (any e) {
                foo(0);
            }
        }
    }
    function t12(a, boom) {
        var r = a ? 1 : 2;
        try {
            foo(boom);
        } catch (any e) {
            foo(0);
        }
        return r;
    }
    function t13(a, boom) {
        try {
            foo(boom);
            if (a) {
                foo(0);
                var q = a ? 1 : 2;
            }
        } catch (any e) {
            foo(0);
        }
    }
    function t14(a, boom) {
        try {
            foo(0);
            if (a && boom) {
                foo(0);
            }
        } catch (any e) {
            foo(0);
        }
    }
    function t15(a, boom) {
        try {
            foo(0);
            for (var i = 1; i <= 2; i++) {
                foo(boom);
            }
        } catch (any e) {
            var y = a ? 1 : 2;
        }
    }
    function foo(boom) { if (boom) { throw(type = "x", message = "boom"); } return 1; }
}
