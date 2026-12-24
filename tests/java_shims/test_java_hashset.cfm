<cfscript>
// java.util.HashSet / LinkedHashSet as seen from CFML on Lucee 7.1: an object (isObject
// is true, isArray is false) that the array BIFs still read. Every expected value
// comes from a Lucee 7.1.2.191 run.
suiteBegin("java.util.HashSet / LinkedHashSet");

function hsMk(cn, items) {
    var c = createObject("java", cn).init();
    for (var i in items) c.add(i);
    return c;
}
function hsThrown(f) {
    try { f(); return "none"; } catch (any e) { return e.type & " | " & e.message; }
}
function hsH() { return hsMk("java.util.HashSet", ["banana", "apple", "cherry"]); }
function hsL() { return hsMk("java.util.LinkedHashSet", ["b", "a", "c"]); }

// ---- identity / interop ----
s = hsL();
assert("getClass().getName()", s.getClass().getName(), "java.util.LinkedHashSet");
assert("HashSet class", hsH().getClass().getName(), "java.util.HashSet");
assertFalse("isArray is false for a Set", isArray(s));
assertTrue("isObject is true for a Set", isObject(s));
assertFalse("isStruct", isStruct(s));
assertFalse("isSimpleValue", isSimpleValue(s));
assert("size()", s.size(), 3);
assert("arrayLen() reads a Set", arrayLen(s), 3);
assert("toString()", s.toString(), "[b, a, c]");
assert("arrayToList()", arrayToList(s), "b,a,c");
assert("arrayToList() delimiter", arrayToList(s, ";"), "b;a;c");
o = "";
for (x in s) o &= x;
assert("for-in iterates the elements", o, "bac");
o = "n";
for (x in hsMk("java.util.HashSet", [])) o &= "x";
assert("for-in over an empty set", o, "n");
assert("arrayMap() reads a Set", arrayToList(arrayMap(s, function(x) { return uCase(x); })), "B,A,C");
assert("arrayFilter() reads a Set", arrayToList(arrayFilter(s, function(x) { return x != "a"; })), "b,c");
o = "";
arrayEach(s, function(x) { o &= x; });
assert("arrayEach() reads a Set", o, "bac");
assert("arrayFirst()", arrayFirst(s), "b");
assert("arrayLast()", arrayLast(s), "c");
assert("arrayReverse()", arrayToList(arrayReverse(s)), "c,a,b");
assert("arraySlice()", arrayToList(arraySlice(s, 2)), "a,c");
assert("arrayContains() answers the position", arrayContains(s, "a"), 2);
assert("arrayReduce()", arrayReduce(s, function(acc, x) { return acc & x; }, ""), "bac");
assertFalse("arrayIsEmpty()", arrayIsEmpty(s));
assertFalse("isEmpty() sees a Set as its string form, never empty", isEmpty(hsMk("java.util.HashSet", [])));
assertTrue("arrayIsEmpty() of an empty Set", arrayIsEmpty(hsMk("java.util.HashSet", [])));
assertFalse("a Set has no get(index)", hsThrown(function() { hsL().get(0); }) == "none");
assert("get(index) fails as a missing method", listFirst(hsThrown(function() { hsL().get(0); }), " "),
    "java.lang.NoSuchMethodException");
assert("unknown method type", listFirst(hsThrown(function() { hsL().foo(1); }), " "),
    "java.lang.NoSuchMethodException");
assert("a Set has no CFML member map()", listFirst(hsThrown(function() { hsL().map(function(x) { return x; }); }), " "),
    "java.lang.NoSuchMethodException");
assert("a new, uninitialised object is empty", createObject("java", "java.util.HashSet").size(), 0);

assertFalse("isValid('array') is false for a Set", isValid("array", s));
assertTrue("isInstanceOf java.util.Set", isInstanceOf(s, "java.util.Set"));

// ---- reference semantics ----
alias = s;
alias.add("z");
assert("an alias sees the mutation", s.size(), 4);
s.remove("z");
d = duplicate(s);
d.add("q");
assert("duplicate() is independent", s.size(), 3);
assert("duplicate() class", d.getClass().getName(), "java.util.LinkedHashSet");
c = s.clone();
c.add("q");
assert("clone() is independent", s.size() & "," & c.size(), "3,4");
assert("clone() class", c.getClass().getName(), "java.util.LinkedHashSet");

// ---- constructors ----
assert("init(capacity)", createObject("java", "java.util.HashSet").init(100).size(), 0);
assert("init(capacity, loadFactor)", createObject("java", "java.util.HashSet").init(100, 0.5).size(), 0);
assert("init(collection) drops duplicates", createObject("java", "java.util.LinkedHashSet").init(hsMk("java.util.ArrayList", ["c", "a", "c"])).toString(), "[c, a]");
assert("init(cfarray)", createObject("java", "java.util.LinkedHashSet").init(["b", "a", "b"]).toString(), "[b, a]");
assert("HashSet init(collection)", createObject("java", "java.util.HashSet").init(["b", "a", "b"]).toString(), "[a, b]");

// ---- add / remove / contains ----
x = hsH();
assertFalse("add(existing) is false", x.add("apple"));
assertTrue("add(new) is true", x.add("kiwi"));
assert("size after adds", x.size(), 4);
assertTrue("remove(present)", x.remove("apple"));
assertFalse("remove(absent)", x.remove("nope"));
assertTrue("contains()", hsH().contains("apple"));
assertFalse("contains() is case sensitive", hsH().contains("Apple"));
x = hsMk("java.util.LinkedHashSet", ["a", "b"]);
x.add("a");
assert("re-adding keeps the original position", x.toString(), "[a, b]");
x = hsMk("java.util.HashSet", [1]);
assertTrue("contains(1) of [1]", x.contains(1));
assertFalse("contains('1') of [1]: Long and String differ", x.contains("1"));
x = hsMk("java.util.HashSet", [1, "1"]);
assert("1 and '1' are different elements", x.size(), 2);
x = hsH();
x.clear();
assert("clear()", x.size() & x.isEmpty(), "0true");

// ---- bulk operations ----
x = hsH();
assertTrue("addAll(changed)", x.addAll(hsMk("java.util.ArrayList", ["apple", "fig"])));
assertFalse("addAll(unchanged)", x.addAll(hsMk("java.util.ArrayList", ["apple"])));
assert("size after addAll", x.size(), 4);
x = hsH();
assertTrue("addAll(cfarray)", x.addAll(["q", "r"]));
assert("size after addAll(cfarray)", x.size(), 5);
x = hsH();
assertTrue("removeAll(changed)", x.removeAll(["apple", "zzz"]));
assertFalse("removeAll(unchanged)", x.removeAll(["zzz"]));
assert("after removeAll", x.toString(), "[banana, cherry]");
x = hsH();
assertTrue("retainAll(changed)", x.retainAll(["apple"]));
assertFalse("retainAll(unchanged)", x.retainAll(["apple"]));
assert("after retainAll", x.toString(), "[apple]");
assertTrue("containsAll(list)", hsH().containsAll(hsMk("java.util.ArrayList", ["apple"])));
assertFalse("containsAll(missing)", hsH().containsAll(["apple", "zz"]));
x = hsH();
assertTrue("removeIf", x.removeIf(function(e) { return left(e, 1) == "a"; }));
assert("after removeIf", x.toString(), "[banana, cherry]");
o = "";
hsL().forEach(function(e) { o &= e; });
assert("forEach", o, "bac");
// The NPE text is the JVM's "helpful NullPointerException". The name it gives the null
// parameter depends on how the JDK was built: "c" on one build, "<parameter1>" (no local
// variable table) on another, e.g. Java 21. RustCFML always says "c" and is checked
// strictly; any other engine accepts either name.
hsAddAllNull = hsThrown(function() { hsH().addAll(javacast("null", "")); });
if (!isRustCFML()) hsAddAllNull = reReplace(hsAddAllNull, 'because "(c|<parameter1>)" is null', 'because "c" is null');
assert("addAll(null)", hsAddAllNull,
    'java.lang.NullPointerException | Cannot invoke "java.util.Collection.iterator()" because "c" is null');

// ---- iterators ----
it = hsL().iterator();
o = "";
while (it.hasNext()) o &= it.next();
assert("iterator()", o, "bac");
assert("LinkedHashSet iterator class", hsL().iterator().getClass().getName(), "java.util.LinkedHashMap$LinkedKeyIterator");
assert("HashSet iterator class", hsH().iterator().getClass().getName(), "java.util.HashMap$KeyIterator");
assert("iterator exhausted", hsThrown(function() { hsMk("java.util.HashSet", []).iterator().next(); }),
    "java.util.NoSuchElementException | java.util.NoSuchElementException");
x = hsL();
it = x.iterator();
it.next();
it.remove();
assert("iterator.remove()", x.toString(), "[a, c]");
x = hsL();
it = x.iterator();
it.next();
x.add("z");
assert("ConcurrentModificationException", hsThrown(function() { it.next(); }),
    "java.util.ConcurrentModificationException | java.util.ConcurrentModificationException");

// ---- toArray ----
arr = hsL().toArray();
assertTrue("toArray() is an array", isArray(arr));
assert("toArray() elements", arrayToList(arr), "b,a,c");

// ---- equals / hashCode / toString ----
assertTrue("equals(Set)", hsH().equals(hsMk("java.util.TreeSet", ["apple", "banana", "cherry"])));
assertFalse("equals(List)", hsH().equals(hsMk("java.util.ArrayList", ["apple", "banana", "cherry"])));
assertFalse("equals(cfarray)", hsMk("java.util.HashSet", ["b"]).equals(["b"]));
assertFalse("equals(different)", hsH().equals(hsMk("java.util.HashSet", ["apple"])));
assert("hashCode()", hsH().hashCode(), 1630128216);
assert("hashCode() of an empty set", hsMk("java.util.HashSet", []).hashCode(), 0);
assert("hashCode() of numbers", hsMk("java.util.HashSet", [1, 2, 3]).hashCode(), 6);
assert("toString() of an empty set", hsMk("java.util.HashSet", []).toString(), "[]");
assert("toString() nested", hsMk("java.util.HashSet", [hsMk("java.util.ArrayList", ["a"])]).toString(), "[[a]]");

// ---- HashSet iteration order is the JVM's bucket order ----
words = ["banana", "apple", "cherry", "date", "elderberry", "fig", "grape", "zebra", "Alpha", "beta", "x", "y", "z", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen"];
assert("HashSet order, 30 strings (table resized twice)", hsMk("java.util.HashSet", words).toString(),
    "[date, cherry, nine, fig, seven, elderberry, two, three, thirteen, eight, apple, four, sixteen, ten, five, beta, banana, zebra, fifteen, six, one, grape, fourteen, seventeen, twelve, Alpha, x, y, z, eleven]");
assert("HashSet order, three strings", hsH().toString(), "[banana, apple, cherry]");
assert("HashSet order, mixed types", hsMk("java.util.HashSet", ["a", 1, 2, "b", true, false, 1.5, 2.5, "A"]).toString(),
    "[a, 1, A, 2, b, 2.5, false, 1.5, true]");
assert("HashSet(collection) order", createObject("java", "java.util.HashSet").init(words).toString(),
    createObject("java", "java.util.HashSet").init(words).toString());
assert("LinkedHashSet keeps insertion order", hsMk("java.util.LinkedHashSet", words).toString(),
    "[" & arrayToList(words, ", ") & "]");

// ---- the array BIFs mutate nothing on a Set (Lucee answers true and leaves it) ----
x = hsL();
assertTrue("arrayAppend() on a Set answers true", arrayAppend(x, "z"));
assert("arrayAppend() leaves the Set alone", x.size(), 3);

// ---- Lucee-only unsupported surface stays unsupported ----
assert("an unknown method on a Set", listFirst(hsThrown(function() { hsL().nosuchmethod(); }), " "), "java.lang.NoSuchMethodException");

suiteEnd();
</cfscript>
