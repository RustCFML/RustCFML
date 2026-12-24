<cfscript>
// hash() and toString() of a deeply nested value used to recurse one native frame
// per level and abort the process (a stack overflow is not catchable). The
// stringifier now stops at the native stack's headroom, like a cycle.
// RustCFML-only: Lucee's own limits differ.
suiteBegin("Deep value stringify: hash() / toString() do not abort");

function nestArrays(n) {
    var a = [];
    for (var i = 1; i <= n; i++) { a = [a]; }
    return a;
}
function nestStructs(n) {
    var a = {};
    for (var i = 1; i <= n; i++) { a = {x: a}; }
    return a;
}

deepA = nestArrays(60000);
assertTrue("hash() of 60000 nested arrays returns a hash", len(hash(deepA)) == 32);
assertTrue("toString() of 60000 nested arrays returns a string", len(deepA.toString()) > 0);

deepS = nestStructs(60000);
assertTrue("hash() of 60000 nested structs returns a hash", len(hash(deepS)) == 32);
assertTrue("toString() of 60000 nested structs returns a string", len(deepS.toString()) > 0);

// shallow values are untouched
assert("toString() of a shallow nested array", [[1],[2]].toString(), "[[1], [2]]");

// A postfix chain (a.b.c...) is capped at 2000 links: a parse error, not an abort.
assertThrows("a 2001-link member chain is a catchable parse error", function() {
    evaluate("a" & repeatString(".b", 2001));
});
assertThrows("a 2001-link index chain is a catchable parse error", function() {
    evaluate("a" & repeatString("[1]", 2001));
});
okChain = {}; okChain.b = okChain;
assertTrue("a 1500-link member chain still evaluates", isStruct(evaluate("okChain" & repeatString(".b", 1500))));

suiteEnd();
</cfscript>
