<cfscript>
// java.util.ArrayList / java.util.LinkedList as seen from CFML on Lucee 7.1:
// a reference object that is an array to the array BIFs (isArray is true) but is
// NOT a CFML array. Every expected value below comes from a Lucee 7.1.2.191 run.
suiteBegin("java.util.ArrayList / LinkedList");

function alMk(cn, items) {
    var c = createObject("java", cn).init();
    for (var i in items) c.add(i);
    return c;
}
function alThrown(f) {
    try { f(); return "none"; } catch (any e) { return e.type & " | " & e.message; }
}
function alL() { return alMk("java.util.ArrayList", ["a", "b", "c"]); }

// ---- identity / interop ----
l = alL();
assert("getClass().getName()", l.getClass().getName(), "java.util.ArrayList");
assertTrue("isArray is true for a List", isArray(l));
assertFalse("isStruct", isStruct(l));
assertFalse("isSimpleValue", isSimpleValue(l));
assertFalse("isObject is false for a List", isObject(l));
assert("size()", l.size(), 3);
assert("arrayLen()", arrayLen(l), 3);
assert("toString()", l.toString(), "[a, b, c]");
assert("arrayToList()", arrayToList(l), "a,b,c");
assert("arrayToList() delimiter", arrayToList(l, "-"), "a-b-c");
assert("serializeJSON()", serializeJSON(l), '["a","b","c"]');
s = "";
for (x in l) s &= x;
assert("for-in iterates the elements", s, "abc");
assert("arrayMap()", arrayToList(arrayMap(l, function(x) { return uCase(x); })), "A,B,C");
assert("arrayFilter()", arrayToList(arrayFilter(l, function(x) { return x != "b"; })), "a,c");
s = "";
arrayEach(l, function(x) { s &= x; });
assert("arrayEach()", s, "abc");
assert("arrayFirst()", arrayFirst(l), "a");
assert("arrayLast()", arrayLast(l), "c");
assertTrue("arrayContains()", arrayContains(l, "b"));
assertFalse("isEmpty() false", l.isEmpty());
assertTrue("isEmpty() true", alMk("java.util.ArrayList", []).isEmpty());
assertFalse("a List is not a CFML array copy", l.getClass().getName() == "lucee.runtime.type.ArrayImpl");
assert("a new, uninitialised object is empty", createObject("java", "java.util.ArrayList").size(), 0);

assert("len(list)", len(alL()), 3);
assert("list[i] reads (1-based)", alL()[2], "b");
assertTrue("isValid('array')", isValid("array", alL()));
assertTrue("isInstanceOf java.util.List", isInstanceOf(alL(), "java.util.List"));
x = alL();
x[2] = "B";
x[4] = "d";
assert("list[i] = v writes, and grows by one", x.toString(), "[a, B, c, d]");
x[6] = "f";
assert("list[i] = v past the end pads with null", x.toString(), "[a, B, c, d, null, f]");
assert("list[size+1] read fails", left(alThrown(function() { alL()[9]; }), 34), "expression | Key [9] doesn't exist");

// ---- reference semantics ----
alias = l;
alias.add("z");
assert("an alias sees the mutation", l.size(), 4);
l.remove("z");
dup = duplicate(l);
dup.add("q");
assert("duplicate() is independent", l.size(), 3);
cl = l.clone();
cl.add("q");
assert("clone() is independent", l.size() & "," & cl.size(), "3,4");
assert("clone() class", cl.getClass().getName(), "java.util.ArrayList");
st = { x = 1 };
holder = alMk("java.util.ArrayList", [st]);
st.x = 2;
assert("elements are held by reference", holder.get(0).x, 2);

// ---- constructors ----
assert("init(capacity)", createObject("java", "java.util.ArrayList").init(10).size(), 0);
assert("init(collection)", createObject("java", "java.util.ArrayList").init(l).toString(), "[a, b, c]");
assert("init(cfarray)", createObject("java", "java.util.ArrayList").init(["x", "y"]).toString(), "[x, y]");
assert("init(negative capacity)", alThrown(function() { createObject("java", "java.util.ArrayList").init(-1); }),
    "java.lang.IllegalArgumentException | Illegal Capacity: -1");

// ---- add / get / remove ----
x = alL();
assertTrue("add(e) returns true", x.add("d"));
x.add(1, "X");
assert("add(index, e)", x.toString(), "[a, X, b, c, d]");
x.add(5, "END");
assert("add(index == size)", x.toString(), "[a, X, b, c, d, END]");
assert("add(index) out of bounds", alThrown(function() { alL().add(9, "X"); }),
    "java.lang.IndexOutOfBoundsException | Index: 9, Size: 3");
assert("get(index)", alL().get(1), "b");
assert("get(index) with a numeric string", alL().get("1"), "b");
assert("get(size) out of bounds", alThrown(function() { alL().get(3); }),
    "java.lang.IndexOutOfBoundsException | Index 3 out of bounds for length 3");
assert("get(-1) out of bounds", alThrown(function() { alL().get(-1); }),
    "java.lang.IndexOutOfBoundsException | Index -1 out of bounds for length 3");
nl = alMk("java.util.ArrayList", []);
nl.add(javacast("null", ""));
assertTrue("isNull(get(i)) of a null element", isNull(nl.get(0)));
x = alL();
assertTrue("remove(Object) present", x.remove("b"));
assertFalse("remove(Object) absent", x.remove("nope"));
assert("remove(Object) result", x.toString(), "[a, c]");
x = alMk("java.util.ArrayList", ["10", "20", "30"]);
assertTrue("remove(numeric string) removes by value", x.remove("20"));
assert("after remove by value", x.toString(), "[10, 30]");
x = alL();
x.clear();
assert("clear()", x.size() & x.isEmpty(), "0true");

// ---- bulk operations ----
x = alL();
assertTrue("addAll(collection)", x.addAll(alL()));
assert("after addAll", x.toString(), "[a, b, c, a, b, c]");
x = alL();
assertTrue("addAll(cfarray)", x.addAll(["p", "q"]));
assert("after addAll(cfarray)", x.toString(), "[a, b, c, p, q]");
x = alL();
assertTrue("addAll(index, collection)", x.addAll(1, alMk("java.util.ArrayList", ["X", "Y"])));
assert("after addAll(index, c)", x.toString(), "[a, X, Y, b, c]");
assertFalse("addAll(empty) is false", alL().addAll(alMk("java.util.ArrayList", [])));
x = alMk("java.util.ArrayList", ["a"]);
assertTrue("addAll(set)", x.addAll(alMk("java.util.TreeSet", ["z", "y"])));
assert("after addAll(set)", x.toString(), "[a, y, z]");
x = alL();
assertTrue("removeAll", x.removeAll(alMk("java.util.HashSet", ["a", "b"])));
assert("after removeAll", x.toString(), "[c]");
x = alL();
assertTrue("retainAll", x.retainAll(alMk("java.util.HashSet", ["a", "b"])));
assert("after retainAll", x.toString(), "[a, b]");
assertFalse("retainAll no change", alL().retainAll(alL()));
assertTrue("containsAll(set)", alL().containsAll(alMk("java.util.HashSet", ["a", "b"])));
assertTrue("containsAll(cfarray)", alL().containsAll(["a", "b"]));
assertFalse("containsAll missing", alL().containsAll(["a", "zz"]));
x = alL();
assertTrue("removeIf", x.removeIf(function(e) { return e == "b"; }));
assert("after removeIf", x.toString(), "[a, c]");
assertFalse("removeIf no match", alL().removeIf(function(e) { return false; }));
x = alL();
x.replaceAll(function(e) { return uCase(e); });
assert("replaceAll", x.toString(), "[A, B, C]");
s = "";
alL().forEach(function(e) { s &= e; });
assert("forEach", s, "abc");

// ---- searching ----
assert("indexOf", alL().indexOf("c"), 2);
assert("indexOf absent", alL().indexOf("zz"), -1);
assert("indexOf is case sensitive", alL().indexOf("C"), -1);
x = alL();
x.add("a");
assert("lastIndexOf", x.lastIndexOf("a"), 3);
assertTrue("contains()", alL().contains("a"));
assertFalse("contains() absent", alL().contains("zz"));

// ---- sort ----
x = alMk("java.util.ArrayList", ["b", "c", "a"]);
x.sort(function(p, q) { return compare(q, p); });
assert("sort(comparator)", x.toString(), "[c, b, a]");

// ---- subList / toArray ----
assert("subList", alL().subList(1, 3).toString(), "[b, c]");
assert("subList(from > to)", alThrown(function() { alL().subList(2, 1); }),
    "java.lang.IllegalArgumentException | fromIndex(2) > toIndex(1)");
assert("subList(to > size)", alThrown(function() { alL().subList(0, 9); }),
    "java.lang.IndexOutOfBoundsException | toIndex = 9");
arr = alL().toArray();
assertTrue("toArray() is an array", isArray(arr));
assert("toArray() elements", arrayToList(arr), "a,b,c");

// ---- iterators ----
it = alL().iterator();
s = "";
while (it.hasNext()) s &= it.next();
assert("iterator()", s, "abc");
assert("iterator class", alL().iterator().getClass().getName(), "java.util.ArrayList$Itr");
assert("iterator exhausted", alThrown(function() { alMk("java.util.ArrayList", []).iterator().next(); }),
    "java.util.NoSuchElementException | java.util.NoSuchElementException");
x = alL();
it = x.iterator();
it.next();
it.remove();
assert("iterator.remove()", x.toString(), "[b, c]");
assert("iterator.remove() before next()", alThrown(function() { alL().iterator().remove(); }),
    "java.lang.IllegalStateException | java.lang.IllegalStateException");
x = alL();
it = x.iterator();
it.next();
x.add("q");
assert("ConcurrentModificationException", alThrown(function() { it.next(); }),
    "java.util.ConcurrentModificationException | java.util.ConcurrentModificationException");
s = "";
it = alL().iterator();
it.forEachRemaining(function(e) { s &= e; });
assert("forEachRemaining", s, "abc");
it = alL().listIterator();
s = "";
while (it.hasNext()) s &= it.nextIndex() & it.next();
assert("listIterator forward", s, "0a1b2c");
it = alL().listIterator(3);
s = "";
while (it.hasPrevious()) s &= it.previous();
assert("listIterator backward", s, "cba");
x = alL();
it = x.listIterator();
it.next();
it.set("A");
it.add("N");
assert("listIterator set/add", x.toString(), "[A, N, b, c]");
assert("listIterator class", alL().listIterator().getClass().getName(), "java.util.ArrayList$ListItr");
assert("listIterator(bad index)", alThrown(function() { alL().listIterator(5); }),
    "java.lang.IndexOutOfBoundsException | Index: 5, Size: 3");

// ---- equals / hashCode / toString ----
assertTrue("equals(List)", alL().equals(alL()));
assertTrue("equals(LinkedList)", alL().equals(alMk("java.util.LinkedList", ["a", "b", "c"])));
assertTrue("equals(cfarray)", alL().equals(["a", "b", "c"]));
assertFalse("equals(different)", alL().equals(alMk("java.util.ArrayList", ["a"])));
assertFalse("equals(set)", alL().equals(alMk("java.util.LinkedHashSet", ["a", "b", "c"])));
assert("hashCode()", alL().hashCode(), 126145);
assert("hashCode() of an empty list", alMk("java.util.ArrayList", []).hashCode(), 1);
assert("hashCode() of numbers", alMk("java.util.ArrayList", [1, 2, 3]).hashCode(), 30817);
assert("toString() of an empty list", alMk("java.util.ArrayList", []).toString(), "[]");
assert("toString() nested", alMk("java.util.ArrayList", [alL(), "x"]).toString(), "[[a, b, c], x]");
nl.add("x");
assert("toString() null element", nl.toString(), "[null, x]");
assert("toString() booleans", alMk("java.util.ArrayList", [true, false]).toString(), "[true, false]");
assert("toString() struct element", alMk("java.util.ArrayList", [{ a = 1, b = "x" }]).toString(), "[{A={1}, B={x}}]");
assert("toString() cfarray element", alMk("java.util.ArrayList", [[1, 2]]).toString(), "[[1, 2]]");

// ---- a List is an array to the array BIFs, and they mutate it ----
x = alMk("java.util.ArrayList", ["b", "a"]);
arrayAppend(x, "c");
assert("arrayAppend() mutates the list", x.toString(), "[b, a, c]");
arrayPrepend(x, "z");
assert("arrayPrepend()", x.toString(), "[z, b, a, c]");
arrayDeleteAt(x, 1);
assert("arrayDeleteAt()", x.toString(), "[b, a, c]");
arrayInsertAt(x, 1, "i");
assert("arrayInsertAt()", x.toString(), "[i, b, a, c]");
arraySort(x, "text");
assert("arraySort()", x.toString(), "[a, b, c, i]");
arrayDelete(x, "i");
assert("arrayDelete()", x.toString(), "[a, b, c]");
arrayClear(x);
assert("arrayClear()", x.size(), 0);

// ---- CFML array members take precedence over same-named Java methods ----
assert("member map()", arrayToList(alL().map(function(e) { return e & e; })), "aa,bb,cc");
assert("member filter()", arrayToList(alL().filter(function(e) { return e == "a"; })), "a");
s = "";
alL().each(function(e) { s &= e; });
assert("member each()", s, "abc");
assert("member len()", alL().len(), 3);
assert("member toList()", alL().toList("-"), "a-b-c");
assert("member find()", alL().find("c"), 3);
assert("member contains() answers the 1-based position", alL().contains("c"), 3);
assert("member first()", alL().first(), "a");
assert("member last()", alL().last(), "c");
assert("unknown method on a List", left(alThrown(function() { alL().noSuchMethod(); }), 33), "expression | The function [noSuch");

// ---- LinkedList ----
ll = alMk("java.util.LinkedList", ["a", "b"]);
assert("LinkedList class", ll.getClass().getName(), "java.util.LinkedList");
assertTrue("LinkedList isArray", isArray(ll));
ll.addFirst("z");
ll.addLast("y");
assert("addFirst/addLast", ll.toString(), "[z, a, b, y]");
assert("getFirst/getLast", ll.getFirst() & ll.getLast(), "zy");
assert("peek/peekFirst/peekLast", ll.peek() & ll.peekFirst() & ll.peekLast(), "zzy");
assert("poll", ll.poll() & ll.pollLast() & ll.toString(), "zy[a, b]");
assertTrue("offer", ll.offer("c"));
assertTrue("offerFirst", ll.offerFirst("f"));
assert("after offer/offerFirst", ll.toString(), "[f, a, b, c]");
assert("remove() takes the head", ll.remove() & ll.size(), "f3");
assert("removeFirst / removeLast", ll.removeFirst() & ll.removeLast() & ll.toString(), "ac[b]");
assertTrue("peek on an empty list is null", isNull(alMk("java.util.LinkedList", []).peek()));
assertTrue("poll on an empty list is null", isNull(alMk("java.util.LinkedList", []).poll()));
assert("removeFirst on an empty list", alThrown(function() { alMk("java.util.LinkedList", []).removeFirst(); }),
    "java.util.NoSuchElementException | java.util.NoSuchElementException");
assert("getFirst on an empty list", alThrown(function() { alMk("java.util.LinkedList", []).getFirst(); }),
    "java.util.NoSuchElementException | java.util.NoSuchElementException");
assert("element on an empty list", alThrown(function() { alMk("java.util.LinkedList", []).element(); }),
    "java.util.NoSuchElementException | java.util.NoSuchElementException");
assert("LinkedList get out of bounds", alThrown(function() { alMk("java.util.LinkedList", ["a"]).get(5); }),
    "java.lang.IndexOutOfBoundsException | Index: 5, Size: 1");
assert("descendingIterator", alMk("java.util.LinkedList", ["a", "b"]).descendingIterator().next(), "b");
assert("LinkedList init(collection)", createObject("java", "java.util.LinkedList").init(["q", "r"]).toString(), "[q, r]");
x = alMk("java.util.LinkedList", ["a", "b", "a"]);
assertTrue("removeFirstOccurrence", x.removeFirstOccurrence("a"));
assertTrue("removeLastOccurrence", x.removeLastOccurrence("a"));
assert("after removing both", x.toString(), "[b]");
assert("LinkedList iterator class", alMk("java.util.LinkedList", ["a"]).iterator().getClass().getName(),
    "java.util.LinkedList$ListItr");

suiteEnd();
</cfscript>
