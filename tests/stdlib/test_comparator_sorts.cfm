<cfscript>
suiteBegin("Sorting with a comparator");

function csNeg(a, b) { return -1; }
function csPos(a, b) { return 1; }
function csQuery() {
    var q = queryNew("id", "integer");
    for (var i = 1; i <= 5; i++) { queryAddRow(q); querySetCell(q, "id", i); }
    return q;
}

// Lucee orders a query as it does an array, degenerate comparators included.
q = csQuery(); querySort(q, csNeg);
assert("querySort, always -1, reverses", valueList(q.id), "5,4,3,2,1");
q = csQuery(); querySort(q, csPos);
assert("querySort, always 1, keeps the order", valueList(q.id), "1,2,3,4,5");
q = csQuery(); q.sort(csNeg);
assert("q.sort, always -1, reverses", valueList(q.id), "5,4,3,2,1");
q = csQuery(); q.sort(csPos);
assert("q.sort, always 1, keeps the order", valueList(q.id), "1,2,3,4,5");

q = csQuery(); querySort(q, function(a, b) { return b.id - a.id; });
assert("querySort descending", valueList(q.id), "5,4,3,2,1");

// ties keep their order
q = queryNew("g,n", "integer,integer", [[2, 1], [1, 2], [2, 3], [1, 4]]);
q.sort(function(a, b) { return a.g - b.g; });
assert("stable", valueList(q.n), "2,4,1,3");

// O(n log n) comparator calls, not n(n-1)/2
q = queryNew("id", "integer");
for (i = 1; i <= 300; i++) { queryAddRow(q); querySetCell(q, "id", i); }
csCalls = 0;
querySort(q, function(a, b) { csCalls++; return a.id - b.id; });
assertTrue("querySort on 300 rows stays under 3000 calls", csCalls < 3000);

// A comparator may answer with a numeric string; a boolean never moves anything.
q = csQuery(); querySort(q, function(a, b) { return toString(b.id - a.id); });
assert("querySort, string comparator", valueList(q.id), "5,4,3,2,1");
a = [3, 1, 2]; arraySort(a, function(x, y) { return x > y; });
assert("arraySort, boolean comparator keeps the order", arrayToList(a), "3,1,2");

// ordered input costs one call per adjacent pair; merging stays correct
a = []; for (i = 1; i <= 100; i++) { arrayAppend(a, i); }
csCalls = 0;
arraySort(a, function(x, y) { csCalls++; return x - y; });
assert("arraySort on ordered input makes n-1 calls", csCalls, 99);
for (n = 2; n <= 9; n++) {
    a = []; for (i = 1; i <= n; i++) { arrayAppend(a, i); }
    arraySort(a, csNeg);
    b = []; for (i = n; i >= 1; i--) { arrayAppend(b, i); }
    assert("always -1 reverses " & n, arrayToList(a), arrayToList(b));
}
a = [1, 2, 3, 7, 8, 9, 4, 5, 6, 0];
arraySort(a, function(x, y) { return x - y; });
assert("partly ordered input", arrayToList(a), "0,1,2,3,4,5,6,7,8,9");

// structSort(struct, comparator): the comparator gets keys, keys come back
csStruct = [:]; csStruct["a"] = 3; csStruct["b"] = 1; csStruct["c"] = 2;
function csByValue(x, y) { return csStruct[x] - csStruct[y]; }
assert("structSort with a comparator", arrayToList(structSort(csStruct, csByValue)), "b,c,a");
assert("struct.sort with a comparator", arrayToList(csStruct.sort(csByValue)), "b,c,a");
assert("struct.sort with a sort type", arrayToList(csStruct.sort("numeric")), "b,c,a");
assert("struct.sort leaves the struct alone", structKeyList(csStruct), "a,b,c");
assert("structSort, always -1, reverses", arrayToList(structSort(csStruct, csNeg)), "c,b,a");
// Lucee has no comparator form with a sort order, nor for listSort
assertThrows("structSort comparator takes no order", function() { structSort(csStruct, csByValue, "desc"); });
assertThrows("structSort order cannot be a function", function() { structSort(csStruct, "numeric", csNeg); });
assertThrows("listSort takes no comparator", function() { listSort("3,1,2", csNeg); });
assertThrows("list.listSort takes no comparator", function() { var l = "3,1,2"; l.listSort(csNeg); });

// java.util.Collections.sort runs the comparator
a = [1, 3, 2];
createObject("java", "java.util.Collections").sort(a, function(x, y) { return y - x; });
assert("Collections.sort array with comparator", arrayToList(a), "3,2,1");
csList = createObject("java", "java.util.ArrayList").init();
csList.add(1); csList.add(3); csList.add(2);
createObject("java", "java.util.Collections").sort(csList, function(x, y) { return y - x; });
assert("Collections.sort ArrayList with comparator", arrayToList(csList), "3,2,1");

// stringSort() takes the string only. Through evaluate(): Lucee rejects a
// literal two-argument call when it compiles the file.
assert("stringSort orders characters", stringSort("cbAa"), "Aabc");
assertThrows("stringSort takes no second argument", function() { evaluate("stringSort('cba', 'x')"); });

suiteEnd();
</cfscript>
