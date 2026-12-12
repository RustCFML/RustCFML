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

suiteEnd();
</cfscript>
