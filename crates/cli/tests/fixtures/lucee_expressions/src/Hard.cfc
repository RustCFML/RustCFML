component {

    function id(x) { return x; }

    function t01(a, b, c) { var x = a ? b : c; return x; }
    function t02(a, b, c) { var x = a ? (b ? 1 : 2) : 3; return x; }
    function t03(a, b) { if (a && b) { return 1; } return 0; }
    function t04(a, b, c) { if (a || b && c) { return 1; } return 0; }
    function t05(a, b, c) { return id(a ? b : c); }
    function t06(a, b) { var f = function(x) { return x ? 1 : 2; }; return f(a); }
    function t07(n) { var s = 0; for (var i = 0; i < n && s < 10; i++) { s += i; } return s; }
    function t08(a, b) { while (a && b) { a = false; } return 1; }
    function t09(a, b) { var x = a ?: (b ?: "e"); return x; }
    function t10(a, b) { var x = !a ? 1 : 2; var y = (a && b) ? 1 : 2; return x + y; }
    function t11(a, b) { return [a ? 1 : 2, b ? 3 : 4]; }
    function t12(a, b) { var x = a ? 1 : 2; var y = b ? 3 : 4; return x + y; }
    function t13(a) { var s = 0; for (var k in [1, 2, 3]) { s += k; } return s; }
    function t14(a) { switch (a) { case 1: return 1; case 2: return 2; } return 0; }
    function t15(a) { try { return 1 / a; } catch (any e) { return 0; } }
    function t16(a, b) { return "x#a#y#b#"; }
    function t17(a, b) { return a == b; }
    function t18(a, b) { return (a == b) && (a > 0 || b < 0); }
    function t19(a) { return isNull(a) ? "n" : a; }
    function t20(a, b) { var x = a ? id(b ? 1 : 2) : id(3); return x; }

}
