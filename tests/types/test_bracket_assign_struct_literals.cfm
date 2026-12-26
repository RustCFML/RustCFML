<cfscript>
suiteBegin("Bracket key=value ordered struct literals");

// Lucee parses each bracket element as a function argument; a first NAMED
// argument (`k:v` or `k=v`) makes the literal an ORDERED struct. `[a=1]` is
// therefore NOT an array holding an assignment.
function bsKeys(s) {
    return uCase(arrayToList(structKeyArray(s)));
}
function bsDefault(v = [bsd = 1, bse = 2]) {
    return v;
}
function bsEcho(v) {
    return v;
}
function bsLeak() {
    var x = [bslk = 1];
    return isDefined("bslk") || isDefined("local.bslk") || isDefined("variables.bslk");
}

one = [bsa = 1];
assertTrue("[a=1] is a struct", isStruct(one));
assertFalse("[a=1] is not an array", isArray(one));
assert("[a=1] holds the value", one.bsa, 1);
assert("[a=1] has one key", structCount(one), 1);
assertFalse("[a=1] does not assign a variable", bsLeak());

multi = [bsz = 1, bsb = 2, bsm = 3];
assertTrue("[a=1,b=2,c=3] is a struct", isStruct(multi));
assert("[k=v,...] keeps insertion order", bsKeys(multi), "BSZ,BSB,BSM");

mixed1 = [bsa = 1, bsb: 2];
assertTrue("[a=1, b:2] is a struct", isStruct(mixed1));
assert("[a=1, b:2] keys in order", bsKeys(mixed1), "BSA,BSB");
mixed2 = [bsa: 1, bsb = 2];
assertTrue("[a:1, b=2] is a struct", isStruct(mixed2));
assert("[a:1, b=2] keys in order", bsKeys(mixed2), "BSA,BSB");

exprVal = [bsa = 1 + 2, bsb = "x" & "y"];
assert("[a=expr] evaluates the value", exprVal.bsa, 3);
assert("[a=expr] evaluates every value", exprVal.bsb, "xy");

nested = [bsouter = [bsinner = 1]];
assertTrue("nested [a=[b=1]] outer is a struct", isStruct(nested));
assertTrue("nested [a=[b=1]] inner is a struct", isStruct(nested.bsouter));
assert("nested value", nested.bsouter.bsinner, 1);

inCurly = {bsx = [bsa = 1]};
assertTrue("[a=1] inside {} is a struct", isStruct(inCurly.bsx));

d = bsDefault();
assertTrue("function default [a=1] is a struct", isStruct(d));
assert("function default keys in order", bsKeys(d), "BSD,BSE");

arg = bsEcho([bsa = 1]);
assertTrue("call argument [a=1] is a struct", isStruct(arg));
assert("call argument value", arg.bsa, 1);

// Plain arrays are untouched, including ones holding a comparison.
arr = [1, 2, 3];
assertTrue("[1,2,3] is still an array", isArray(arr));
cmp = [1 == 1, 2 == 3];
assertTrue("[1==1] is still an array", isArray(cmp));
assert("[1==1] evaluates the comparison", cmp[1], true);
bsVarA = 5;
varElem = [bsVarA, bsVarA + 1];
assertTrue("[var, expr] is still an array", isArray(varElem));
assert("[var, expr] element values", varElem[2], 6);

// Empty ordered struct forms.
assertTrue("[:] is a struct", isStruct([:]));
assertTrue("[=] is a struct", isStruct([=]));

suiteEnd();
</cfscript>
