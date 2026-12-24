<cfscript>
// java.util.TreeSet as seen from CFML on Lucee 7.1: a sorted Set (natural order, or a
// closure comparator) with the NavigableSet methods. Every expected value comes from
// a Lucee 7.1.2.191 run.
suiteBegin("java.util.TreeSet");

function tsMk(items) {
    var c = createObject("java", "java.util.TreeSet").init();
    for (var i in items) c.add(i);
    return c;
}
function tsThrown(f) {
    try { f(); return "none"; } catch (any e) { return e.type & " | " & e.message; }
}
function tsT() { return tsMk(["banana", "apple", "cherry"]); }

// ---- identity / interop ----
t = tsT();
assert("getClass().getName()", t.getClass().getName(), "java.util.TreeSet");
assertFalse("isArray", isArray(t));
assertTrue("isObject", isObject(t));
assert("toString() is sorted", t.toString(), "[apple, banana, cherry]");
assert("arrayLen()", arrayLen(t), 3);
assert("arrayToList()", arrayToList(t), "apple,banana,cherry");
o = "";
for (x in t) o &= x;
assert("for-in is in order", o, "applebananacherry");
assert("arrayMap()", arrayToList(arrayMap(t, function(x) { return uCase(x); })), "APPLE,BANANA,CHERRY");
assert("natural order is case sensitive (upper case first)", tsMk(["b", "A", "a", "B"]).toString(), "[A, B, a, b]");
assert("numeric strings sort as strings", tsMk(["10", "9", "100"]).toString(), "[10, 100, 9]");
assert("toArray()", arrayToList(t.toArray()), "apple,banana,cherry");
assert("iterator is sorted", { r = (function() { var it = tsT().iterator(); var s = ""; while (it.hasNext()) s &= it.next(); return s; })() }.r, "applebananacherry");
assert("iterator class", tsT().iterator().getClass().getName(), "java.util.TreeMap$KeyIterator");

// ---- add / remove / contains ----
x = tsT();
assertFalse("add(existing)", x.add("apple"));
assertTrue("add(new)", x.add("aardvark"));
assert("sorted after add", x.toString(), "[aardvark, apple, banana, cherry]");
assertTrue("remove(present)", x.remove("apple"));
assertFalse("remove(absent)", x.remove("nope"));
assertTrue("contains()", tsT().contains("apple"));
assertFalse("contains(absent)", tsT().contains("x"));
x.clear();
assert("clear()", x.size() & x.isEmpty(), "0true");
assertTrue("addAll", tsT().addAll(["z", "y"]));
assertTrue("removeAll", tsT().removeAll(["apple"]));
assertTrue("retainAll", tsT().retainAll(["apple"]));
assertTrue("containsAll", tsT().containsAll(["apple", "cherry"]));
x = tsT();
assertTrue("removeIf", x.removeIf(function(e) { return e == "banana"; }));
assert("after removeIf", x.toString(), "[apple, cherry]");

// ---- constructors ----
assert("init(collection) sorts", createObject("java", "java.util.TreeSet").init(["z", "y"]).toString(), "[y, z]");
assert("init(set) sorts", createObject("java", "java.util.TreeSet").init(createObject("java", "java.util.LinkedHashSet").init(["z", "y"])).toString(), "[y, z]");
cs = createObject("java", "java.util.TreeSet").init(function(a, b) { return compareNoCase(a, b); });
cs.add("b");
cs.add("A");
assertFalse("a comparator decides equality", cs.add("a"));
assert("case-insensitive comparator keeps the first", cs.toString(), "[A, b]");
ds = createObject("java", "java.util.TreeSet").init(function(a, b) { return compare(b, a); });
ds.addAll(["b", "a", "c"]);
assert("descending comparator", ds.toString(), "[c, b, a]");
assertTrue("comparator() is null for natural order", isNull(tsT().comparator()));

// ---- NavigableSet ----
assert("first/last", tsT().first() & tsT().last(), "applecherry");
assert("first() of an empty set", tsThrown(function() { tsMk([]).first(); }),
    "java.util.NoSuchElementException | java.util.NoSuchElementException");
assert("last() of an empty set", tsThrown(function() { tsMk([]).last(); }),
    "java.util.NoSuchElementException | java.util.NoSuchElementException");
assert("floor/ceiling/higher/lower", tsT().floor("b") & tsT().ceiling("b") & tsT().higher("banana") & tsT().lower("banana"), "applebananacherryapple");
assertTrue("floor() with no result is null", isNull(tsT().floor("a")));
assertTrue("higher() with no result is null", isNull(tsT().higher("zz")));
x = tsT();
assert("pollFirst/pollLast", x.pollFirst() & x.pollLast() & x.toString(), "applecherry[banana]");
assertTrue("pollFirst() of an empty set is null", isNull(tsMk([]).pollFirst()));
assert("headSet(to)", tsT().headSet("banana").toString(), "[apple]");
assert("headSet(to, inclusive)", tsT().headSet("banana", true).toString(), "[apple, banana]");
assert("tailSet(from)", tsT().tailSet("banana").toString(), "[banana, cherry]");
assert("tailSet(from, exclusive)", tsT().tailSet("banana", false).toString(), "[cherry]");
assert("subSet(from, to)", tsT().subSet("apple", "cherry").toString(), "[apple, banana]");
assert("subSet(from, fi, to, ti)", tsT().subSet("apple", false, "cherry", true).toString(), "[banana, cherry]");
assert("descendingSet()", tsT().descendingSet().toString(), "[cherry, banana, apple]");
assert("descendingIterator()", tsT().descendingIterator().next(), "cherry");

// ---- equals / hashCode / clone ----
assertTrue("equals(HashSet)", tsT().equals(createObject("java", "java.util.HashSet").init(["apple", "banana", "cherry"])));
assert("hashCode()", tsT().hashCode(), 1630128216);
c = tsT();
cl = c.clone();
cl.add("zzz");
assert("clone() is independent", c.size() & "," & cl.size(), "3,4");
assert("clone() class", cl.getClass().getName(), "java.util.TreeSet");

// ---- ordering errors are the JVM's ----
// The class is the JVM's; the message is too, but on Lucee the JVM may have thrown this
// exception so often that HotSpot's fast-throw path reuses a preallocated one WITHOUT a
// message. So the class is always required, and the message is compared whenever there
// is one (RustCFML always has one, so it is checked strictly there).
function tsMixed(f, expectedMessage) {
    var r = tsThrown(f);
    var cls = listFirst(r, " ");
    if (cls != "java.lang.ClassCastException") return r;
    var msg = trim(mid(r, len(cls) + 4, len(r)));
    // With no message Lucee reports the class name in its place.
    if (msg == cls && !isRustCFML()) msg = "";
    if (len(msg) && msg != expectedMessage) return r;
    if (!len(msg) && isRustCFML()) return r;
    return "ok";
}
assert("mixed Long and String", tsMixed(function() { tsMk([1, "a"]); },
    "class java.lang.Long cannot be cast to class java.lang.String (java.lang.Long and java.lang.String are in module java.base of loader 'bootstrap')"), "ok");
assert("mixed String and Long", tsMixed(function() { tsMk(["a", 1]); },
    "class java.lang.String cannot be cast to class java.lang.Long (java.lang.String and java.lang.Long are in module java.base of loader 'bootstrap')"), "ok");
assert("a struct is not Comparable", listFirst(tsThrown(function() { tsMk([{ a = 1 }]); }), " "),
    "java.lang.ClassCastException");
nl = tsMk([]);
assert("null element", listFirst(tsThrown(function() { nl.add(javacast("null", "")); }), " "),
    "java.lang.NullPointerException");

suiteEnd();
</cfscript>
