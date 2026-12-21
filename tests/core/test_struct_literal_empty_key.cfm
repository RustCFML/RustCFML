<cfscript>
suiteBegin("struct literal: a separator with no key is a syntax error");

// Lucee: "Syntax Error, Invalid Construct". RustCFML used to build a struct with a
// single "" key whose value was null.
assertThrows("{:} is not a struct literal", function() { return evaluate("{:}"); });
assertThrows("{= } is not a struct literal", function() { return evaluate("{=}"); });
assertThrows("{:1} has no key", function() { return evaluate("{:1}"); });
assertThrows("{a:1, :2} has an empty second key", function() { return evaluate("{a:1, :2}"); });

// What stays valid.
assert("{} is an empty struct", structCount(evaluate("{}")), 0);
assert("[:] is an empty ordered struct", structCount(evaluate("[:]")), 0);
assert("{a:1} still works", evaluate("{a:1}").a, 1);
assert("a trailing comma still works", structCount(evaluate("{a:1,}")), 1);

suiteEnd();
</cfscript>
