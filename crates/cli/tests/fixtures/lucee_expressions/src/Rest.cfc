component {
    function r1(a, boom) {
        var m = {};
        if (!a) {
            try {
                foo(boom);
                m = {};
                if (isNull(m) || !structCount(m)) {
                    m = structNew();
                    var n = foo(0);
                }
            } catch ("x" e) {
                m = structNew();
            }
        }
        return m;
    }
    function r2(a, boom) {
        var m = {};
        if (isNull(m) || !structCount(m)) {
            m = structNew();
        }
        return m;
    }
    function r3(a, boom) {
        if (a) {
            try {
                foo(boom);
            } catch (any e) {
                foo(0);
                foo(
                    "x",
                    [
                        e,
                        !structKeyExists(local, "thisSuite") || isNull(local.thisSuite) ? {} : local.thisSuite
                    ]
                );
            }
        }
        foo(0);
    }
    function r4(a, boom) {
        try {
            foo(boom);
        } catch (any e) {
            foo(0);
            foo("x", [e, a ? 1 : 2]);
        }
    }
    function r5(a, boom) {
        try {
            foo(boom);
        } catch (any e) {
            foo(0);
            foo("x", !structKeyExists(local, "thisSuite") || isNull(local.thisSuite) ? {} : local.thisSuite);
        }
    }
    function r6(a, boom) {
        try {
            foo(boom);
        } catch (any e) {
            foo(0);
            var z = !structKeyExists(local, "thisSuite") ? {} : 1;
        }
    }
    function r7(a, boom) {
        var z = isNull(local.q) ? {} : 1;
        var y = isNull(q) ? {} : 1;
    }
    function r8(a, boom) {
        var m = {};
        try {
            foo(boom);
            m = {};
            if (isNull(m) || !structCount(m)) {
                m = structNew();
                var n = foo(0);
            }
        } catch ("x" e) {
            m = structNew();
        }
        return m;
    }
    function r9(a, boom) {
        var m = {};
        try {
            foo(boom);
            m = {};
            if (isNull(m) || !structCount(m)) {
                m = structNew();
                foo(0);
            }
        } catch ("x" e) {
            m = structNew();
        }
        return m;
    }
    function r10(a, boom) {
        var m = {};
        try {
            foo(boom);
            m = {};
            if (isNull(m) || !structCount(m)) {
                m = structNew();
            }
        } catch ("x" e) {
            m = structNew();
        }
        return m;
    }
    function r11(a, boom) {
        var m = {};
        try {
            foo(boom);
            if (a) {
                foo(0);
            }
        } catch (any e) {
            m = structNew();
        }
        return m;
    }
    function r12(a, boom) {
        var m = {};
        try {
            foo(boom);
            if (a || boom) {
                foo(0);
            }
        } catch (any e) {
            m = structNew();
        }
        return m;
    }
    function r13(a, boom) {
        var m = {};
        try {
            foo(boom);
            if (a || boom) {
                foo(0);
            }
        } catch ("x" e) {
            m = structNew();
        }
        return m;
    }
    function r14(a, boom) {
        var m = {};
        try {
            foo(boom);
            if (isNull(m) || !structCount(m)) {
                foo(0);
            }
        } catch (any e) {
            m = structNew();
        }
        return m;
    }
    function r15(a, boom) {
        var m = {};
        try {
            foo(boom);
            if (a || boom) {
                foo(0);
            }
        } catch (X e) {
            m = structNew();
        }
        return m;
    }
    function r16(a, boom) {
        var m = {};
        try {
            foo(boom);
            if (a || boom) {
                foo(0);
            }
        } catch ("any" e) {
            m = structNew();
        }
        return m;
    }
    function r17(a, boom) {
        var detail = ""

        try {
            foo(boom)
            var message = (
                a ? "x" : "y"
            )
        } catch ( Any e ) {
            if ( !a && boom ) {
                return this
            }
            foo(0)
        }
        return this
    }
    function r18(a, boom) {
        try {
            foo(boom);
            var message = (
                a ? "x" : "y"
            );
        } catch ( Any e ) {
            foo(0);
        }
    }
    function r19(a, boom) {
        try {
            foo(boom);
        } catch (X e) {
            foo(0);
            foo(
                "x",
                [e, a ? 1 : 2]
            );
        } catch (any e2) {
            foo(0);
        }
    }
    function r20(a, boom) {
        if (a) {
            return a ? 1 : 2;
            return foo(0) ? true : false;
        }
        return boom ? 3 : 4;
    }
    function foo(boom) { if (boom) { throw(type = "x", message = "boom"); } return 1; }
}
