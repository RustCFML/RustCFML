<cfscript>
suiteBegin("for-in with an indexed (bracket) loop variable");

function viaVarLocalBracket() {
    var seen = [];
    for (var local["key"] in {a: 1, b: 2}) {
        arrayAppend(seen, local.key);
    }
    arraySort(seen, "text");
    return arrayToList(seen);
}
assert("var local['key'] binds each struct key", viaVarLocalBracket(), "A,B");

function viaLocalBracketNoVar() {
    var seen = [];
    for (local["item"] in [10, 20, 30]) {
        arrayAppend(seen, local.item);
    }
    return arrayToList(seen);
}
assert("local['item'] without var iterates an array", viaLocalBracketNoVar(), "10,20,30");

function viaStructTarget() {
    var holder = {};
    var last = "";
    for (holder["current"] in ["x", "y", "z"]) {
        last = last & holder["current"];
    }
    return last & "|" & holder.current;
}
assert("a struct member is written each iteration and keeps the last value", viaStructTarget(), "xyz|z");

function viaDynamicKey() {
    var holder = {};
    var name = "slot";
    for (holder[name] in [1, 2]) { }
    return holder.slot;
}
assert("the bracket may hold an expression", viaDynamicKey(), 2);

function viaMixedPath() {
    var holder = {inner: {}};
    for (holder.inner["v"] in [5, 6]) { }
    return holder.inner.v;
}
assert("dotted then bracket path", viaMixedPath(), 6);

function emptyIterable() {
    var holder = {current: "untouched"};
    for (holder["current"] in []) { }
    return holder.current;
}
assert("an empty iterable leaves the target alone", emptyIterable(), "untouched");

function withBreak() {
    var holder = {};
    for (holder["n"] in [1, 2, 3, 4]) {
        if (holder.n == 3) break;
    }
    return holder.n;
}
assert("break keeps the current value", withBreak(), 3);

// the existing forms keep working
function plain() {
    var out = "";
    for (var k in {q: 1}) { out &= k; }
    for (var k2 in [7]) { out &= k2; }
    return out;
}
assert("plain var loop variable", plain(), "Q7");

// an array-index target, then a member of the struct it holds
function viaArrayIndexTarget() {
    var x = [{}, {}];
    var i = 2;
    for (x[i].y in [10, 20, 30]) { }
    return x[2].y & "|" & structCount(x[1]) & "|" & structCount(x[2]);
}
assert("x[i].y writes the member of the indexed element", viaArrayIndexTarget(), "30|0|1");

function viaArrayIndexNoVar() {
    var x = [{}, {}, {}];
    var seen = [];
    for (var x[1].y in ["p", "q"]) { arrayAppend(seen, x[1].y); }
    return arrayToList(seen) & "|" & structCount(x[2]) & "|" & structCount(x[3]);
}
assert("x[1].y with var iterates and leaves other elements alone", viaArrayIndexNoVar(), "p,q|0|0");

function viaArrayElementItself() {
    var x = [0, 0];
    for (x[2] in [7, 8, 9]) { }
    return arrayToList(x);
}
assert("an array element itself is a valid target", viaArrayElementItself(), "0,9");

// nested bracket loops and two loops in one function use distinct temps
function nestedBracketLoops() {
    var h = {};
    var out = "";
    for (h["a"] in [1, 2]) {
        for (h["b"] in [10, 20]) {
            out &= (h.a + h.b) & ",";
        }
    }
    for (h["c"] in [5]) { out &= h.c; }
    return out;
}
assert("nested and sequential bracket loops do not collide", nestedBracketLoops(), "11,21,12,22,5");

// the hidden loop helper is not part of the local scope listing
function localListing() {
    var holder = {};
    for (holder["v"] in [1, 2]) { }
    return uCase(structKeyList(local)) & "|" & findNoCase("forin", serializeJSON(local));
}
assert("local scope lists only real locals", localListing(), "HOLDER|0");

// template top level (no function, no local scope)
topLevel = {};
for (topLevel["v"] in [1, 2, 3]) { }
assert("top level: struct member target", topLevel.v, 3);

topArr = [{}, {}];
topI = 2;
for (topArr[topI].y in [10, 20, 30]) { }
assert("top level: x[i].y target", topArr[2].y & "|" & structCount(topArr[1]), "30|0");

// (`var` with a bracket target outside a function is not tested: on Lucee a
// top-level `var` means the local scope, which does not exist there.)

assert("top level: no helper leaks into variables", findNoCase("forin", structKeyList(variables)), 0);

// component method
fx = new ForInBracketTargetFixture();
assert("method: variables-scope target", fx.fillVariables(), 3);
assert("method: this-scope target", fx.fillThis(), "b");
assert("method: this scope holds the result", fx.bag.cur, "b");
assert("method: local scope lists only real locals", uCase(fx.localKeys()), "HOLDER");
assert("method: local scope serialization has no helper", fx.localJson(), 0);

suiteEnd();
</cfscript>
