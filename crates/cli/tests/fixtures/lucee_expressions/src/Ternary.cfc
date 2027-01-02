// Ternaries that hold && / || / ?: in their consequent or their alternate. Lucee 7.0.x (before 7.1.2.130, LDEV-5977) gives the alternate of a
// ternary the position of its consequent: the statements marked "7.0 leaves out" are not measured there (their decisions would be matched with
// the wrong source), and measured with their spans on Lucee 7.1.2.130 and later.
component {
    // 7.0 leaves out: two && decisions, which 7.0 attributes both to the first pair
    function t1(c, a, b, d, e) { var x = c ? (a && b) : (d && e); return x; }
    // 7.0 leaves out: the alternate holds a decision the AST does not show
    function t2(c, a, b) { var x = c ? 1 : (a || b); return x; }
    // 7.0 leaves out
    function t3(c, a, b) { var x = c ? (a || b) : 2; return x; }
    // a ternary in the left operand of an &&: the ternary has no decision of its own inside
    function t4(c, a) { var x = (c ? 1 : 2) && a; return x; }
    // 7.0 leaves out: a ternary in the alternate of another one
    function t5(c, a, b) { var x = c ? a : (b ? 1 : 2); return x; }
    // 7.0 leaves out: a ternary in the consequent of another one
    function t6(c, a, b) { var x = c ? (a ? 1 : 2) : b; return x; }
    // a ternary in a condition: the if is measured, the ternary in its test is not part of the statement's jumps
    function t7(c, a, b) { if ((c ? a : b) && a) { return 1; } return 2; }
    // two ternaries in one statement, no decision inside them
    function t8(c, a) { var x = (c ? 1 : 2) + (a ? 3 : 4); return x; }
}
