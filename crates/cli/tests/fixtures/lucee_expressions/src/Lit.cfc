component {
    function n1(a) { return a == null ? 1 : 2; }
    function n2(a) { var x = null; return x; }
    function n3(a) { return a ?: null; }
    function n4(a) { return (a ? true : false); }
    function n5(a) { return (a ? false : true); }
    function n6(a) { return a ? 1 : null; }
    function n7(a) { return isNull(a) ? 1 : 2; }
    function n8(a, b) { return (a == b ? true : false); }
    function n9(a) { return a ? "x" : ""; }
    function n10(a) { return (a ? true : false) && a; }
    function n11(a) { var x = a ? true : false; return x; }
    function n12(a) { if (a ? true : false) { return 1; } return 2; }
    function n13(a) { return !isNull(a) ? 1 : 2; }
    function n14(a) { return a ?: 0; }
    function n15(a) { return a ?: ""; }
    function n16(a) { return a ?: []; }
    function n17(a) { return a ?: now(); }
    function n18(a) { return a ?: true; }
}
