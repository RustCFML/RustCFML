<cfscript>
// Collections.unmodifiableList / unmodifiableSet: a read-only VIEW of a collection.
// It sees later changes to the collection it wraps, and refuses every path that
// would change it, each with the error Lucee 7.1.2 gives for that path.
suiteBegin("java.util collections: unmodifiable views");

function umMk(items, cn = "java.util.ArrayList") {
    var c = createObject("java", cn).init();
    for (var i in items) c.add(i);
    return c;
}
function umThrown(f) {
    try { f(); return "none"; } catch (any e) { return e.type & " | " & e.message; }
}
UOE = "java.lang.UnsupportedOperationException | java.lang.UnsupportedOperationException";

C = createObject("java", "java.util.Collections");
base = umMk([1, 2, 3]);
u = C.unmodifiableList(base);

assert("class of a view of an ArrayList", u.getClass().getName(), "java.util.Collections$UnmodifiableRandomAccessList");
assertTrue("a view of a list is an array", isArray(u));
assert("size", u.size(), 3);
assert("get / index read", u[2] & u.get(0), "21");
assert("for-in reads it", (function() { var n = 0; for (x in u) n += x; return n; })(), 6);
assert("len", len(u), 3);
assert("serializeJSON", serializeJSON(u), "[1,2,3]");
assert("toString", u.toString(), "[1, 2, 3]");
assertTrue("equals the list it wraps", u.equals(base));
base.add(4);
assert("the view sees a later change to its list", u.size(), 4);
assertTrue("instanceof java.util.List", isInstanceOf(u, "java.util.List"));
assertFalse("not an ArrayList", isInstanceOf(u, "java.util.ArrayList"));

// ---- Java methods and the array members that Lucee throws UnsupportedOperationException for ----
assert("add", umThrown(function() { u.add(9); }), UOE);
assert("add(index, value)", umThrown(function() { u.add(0, 9); }), UOE);
assert("addAll", umThrown(function() { u.addAll([1]); }), UOE);
assert("remove(value)", umThrown(function() { u.remove(1); }), UOE);
assert("removeAll", umThrown(function() { u.removeAll([1]); }), UOE);
assert("removeIf", umThrown(function() { u.removeIf(function(x) { return true; }); }), UOE);
assert("replaceAll", umThrown(function() { u.replaceAll(function(x) { return x; }); }), UOE);
assert("clear()", umThrown(function() { u.clear(); }), UOE);
assert("append member", umThrown(function() { u.append(5); }), UOE);
assert("sort member", umThrown(function() { u.sort("numeric"); }), UOE);
assert("index assignment", umThrown(function() { u[1] = 9; }), UOE);
assert("arrayClear", umThrown(function() { arrayClear(u); }), UOE);
assert("arraySort", umThrown(function() { arraySort(u, "numeric", "desc"); }), UOE);
assert("arrayAppend", umThrown(function() { arrayAppend(u, 5); }), UOE);
assert("arrayPush", umThrown(function() { arrayPush(u, 5); }), UOE);
assert("arrayPrepend", umThrown(function() { arrayPrepend(u, 5); }), UOE);
assert("arrayResize", umThrown(function() { arrayResize(u, 10); }), UOE);
assert("fused arrayAppend on a variable", umThrown(function() { var v = u; arrayAppend(v, 7); }), UOE);
assert("iterator.remove", umThrown(function() { var it = u.iterator(); it.next(); it.remove(); }), UOE);

// ---- the array functions Lucee checks before it reaches the list ----
assert("arraySet", umThrown(function() { arraySet(u, 1, 1, 9); }), "expression | can not set Element at position [1]");
assert("arrayDeleteAt", umThrown(function() { arrayDeleteAt(u, 1); }), "expression | can not remove Element at position [1]");
assert("arrayDelete", umThrown(function() { arrayDelete(u, 1); }), "expression | can not remove Element at position [1]");
assert("arraySplice", umThrown(function() { arraySplice(u, 1, 1); }), "expression | can not remove Element at position [1]");
assert("deleteAt member", umThrown(function() { u.deleteAt(1); }), "expression | can not remove Element at position [1]");
assert("arrayInsertAt", umThrown(function() { arrayInsertAt(u, 1, 5); }),
    "expression | can't insert value to array at position 1, array goes from 1 to 4");
assert("arrayPop", umThrown(function() { arrayPop(u); }), "expression | can not pop Element from array");
assert("arrayShift", umThrown(function() { arrayShift(u); }), "expression | can not pop Element from array");
assert("arraySwap", umThrown(function() { arraySwap(u, 1, 2); }), "expression | can't swap values of array");
assertFalse("arrayDelete of a value that is not there changes nothing", arrayDelete(u, 99));

// ---- what still works: reads and the copies the array functions return ----
assert("arrayMap", serializeJSON(arrayMap(u, function(x) { return x; })), "[1,2,3,4]");
assert("reverse is a copy", serializeJSON(u.reverse()), "[4,3,2,1]");
assert("removeDuplicates is a copy", serializeJSON(u.removeDuplicates()), "[1,2,3,4]");
assert("the view and its list are unchanged", u.toString() & " " & base.toString(), "[1, 2, 3, 4] [1, 2, 3, 4]");
base.add(5);
assert("the view still follows its list", u.size(), 5);

// ---- a Set view ----
us = C.unmodifiableSet(umMk([1, 2], "java.util.LinkedHashSet"));
assert("class of a Set view", us.getClass().getName(), "java.util.Collections$UnmodifiableSet");
assert("add", umThrown(function() { us.add(9); }), UOE);
assert("remove", umThrown(function() { us.remove(1); }), UOE);
assert("clear", umThrown(function() { us.clear(); }), UOE);
assert("iterator.remove", umThrown(function() { var it = us.iterator(); it.next(); it.remove(); }), UOE);
assertTrue("contains", us.contains(1));
assert("size", us.size(), 2);
assertTrue("equals", us.equals(umMk([1, 2], "java.util.LinkedHashSet")));

// ---- not a view: a plain CFML array stays an ordinary value, and a copy is writable ----
plain = [1, 2];
assert("unmodifiableList of a CFML array is that array", serializeJSON(C.unmodifiableList(plain)), "[1,2]");
cp = umMk(C.unmodifiableList(base));
cp.add(99);
assert("a new ArrayList built from a view is writable", cp.size(), 6);

suiteEnd();
</cfscript>
