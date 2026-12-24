<cfscript>
suiteBegin("querySort / q.sort with a comparator");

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

// stringSort() takes the string only. Through evaluate(): Lucee rejects a
// literal two-argument call when it compiles the file.
assert("stringSort orders characters", stringSort("cbAa"), "Aabc");
assertThrows("stringSort takes no second argument", function() { evaluate("stringSort('cba', 'x')"); });

suiteEnd();
</cfscript>
