<cfscript>
// Building a large HashSet / LinkedHashSet / TreeSet must cost about n, not n^2:
// the elements are looked up by hash (hash sets) or by binary search over the
// elements in place (TreeSet), not by a scan that copies the whole set.
//
// Timed as a RATIO, so a slow machine does not fail it: quadrupling the size
// must cost nowhere near 16 times as much. A quadratic build costs ~16x; a
// linear (or n log n) one ~4-5x. The tolerance is ~2x the honest figure.
suiteBegin("java.util collections: sets build in about linear time");

// Zero-padded strings: ascending in natural order, and one type in every set
// (a TreeSet refuses to compare a Long with a Double).
function scKey(i) { return "k" & right("00000000" & i, 8); }
function scBuild(cn, n) {
    var s = createObject("java", cn).init();
    var t = getTickCount();
    for (var i = 1; i <= n; i++) s.add(scKey(i));
    return {ms: getTickCount() - t, set: s};
}
// a floor so that a fast first run (noise) cannot make the ratio meaningless
function scRatio(cn, small, big) {
    var a = scBuild(cn, small);
    var b = scBuild(cn, big);
    return {a: a, b: b, ratio: b.ms / max(a.ms, 150)};
}

for (cn in ["java.util.HashSet", "java.util.LinkedHashSet", "java.util.TreeSet"]) {
    r = scRatio(cn, 5000, 20000);
    assert(cn & " holds every element", r.b.set.size(), 20000);
    assertTrue(cn & " contains finds the last element", r.b.set.contains(scKey(20000)));
    assertFalse(cn & " contains rejects a missing element", r.b.set.contains(scKey(20001)));
    assertTrue(cn & ": 4x the elements costs less than 9x the time (took " & r.a.ms & "ms, then " & r.b.ms & "ms)", r.ratio < 9);
}

// removal and membership stay correct after the index has been built and changed
s = createObject("java", "java.util.HashSet").init();
for (i = 1; i <= 50; i++) s.add(scKey(i));
for (i = 1; i <= 50; i += 2) s.remove(scKey(i));
assert("size after removing the odd numbers", s.size(), 25);
assertFalse("a removed element is gone", s.contains(scKey(7)));
assertTrue("a kept element is still there", s.contains(scKey(8)));
assertTrue("re-adding a removed element", s.add(scKey(7)));
assertFalse("adding a present element", s.add(scKey(8)));
assertTrue("contains sees the re-added element", s.contains(scKey(7)));
s.clear();
assertFalse("contains after clear", s.contains(scKey(8)));
assertTrue("add after clear", s.add(scKey(8)));
t = createObject("java", "java.util.HashSet").init();
t.add("a"); t.add("b");
iter = t.iterator();
iter.next();
iter.remove();
assert("iterator.remove keeps membership right", t.size(), 1);
assertFalse("the removed one is gone", t.contains("a") && t.contains("b"));

suiteEnd();
</cfscript>
