<cfscript>
// java.util collections meeting the rest of the engine: JSON, the array/query
// BIFs, query parameters, type checks, member functions that change the list.
// Every expected value below comes from a Lucee 7.1.2 run.
suiteBegin("java.util collections: interop with BIFs, JSON, queries and types");

function icMk(items, cn = "java.util.ArrayList") {
    var c = createObject("java", cn).init();
    for (var i in items) c.add(i);
    return c;
}
function icThrown(f) {
    try { f(); return "none"; } catch (any e) { return e.type & " | " & e.message; }
}

// ---- serializeJSON: a collection anywhere in the value, not only at the top ----
l = icMk([1, 2, 3]);
assert("JSON of a list in a struct", serializeJSON({ids: l}), '{"IDS":[1,2,3]}');
assert("JSON of a list in an array", serializeJSON([l]), "[[1,2,3]]");
assert("JSON of a list of lists", serializeJSON(icMk([icMk([1]), "x"])), '[[1],"x"]');
assert("JSON of a list in a query cell",
    serializeJSON(queryNew("a", "object", [[l]])), '{"COLUMNS":["a"],"DATA":[[[1,2,3]]]}');
assert("JSON of a list at the top", serializeJSON(l), "[1,2,3]");

// ---- array BIFs that read or change a list ----
assert("arrayMerge(list, array)", serializeJSON(arrayMerge(l, [9])), "[1,2,3,9]");
assert("arrayMerge(array, list)", serializeJSON(arrayMerge([9], l)), "[9,1,2,3]");
a = [0];
arrayAppend(a, l, true);
assert("arrayAppend(array, list, merge=true)", serializeJSON(a), "[0,1,2,3]");
a = [0];
a.append(icMk([1, 2]), true);
assert("array.append(list, true)", serializeJSON(a), "[0,1,2]");
assert("array.merge(list)", serializeJSON([0].merge(l)), "[0,1,2,3]");
m = icMk([1]);
arrayPush(m, 5);
assert("arrayPush grows the list", m.toString(), "[1, 5]");
m = icMk([1]);
arrayUnshift(m, 5);
assert("arrayUnshift grows the list", m.toString(), "[5, 1]");
m = icMk([1, 2]);
assert("arrayPop answers the last element", arrayPop(m) & "/" & m.size(), "2/1");
m = icMk([1, 2]);
assert("arrayShift answers the first element", arrayShift(m) & "/" & m.size(), "1/1");
assertTrue("arrayIndexExists", arrayIndexExists(l, 2));
assertFalse("arrayIndexExists past the end", arrayIndexExists(l, 9));
assert("[[1,2,3]].contains(list) reads the list as an array", [[1, 2, 3]].contains(icMk([1, 2, 3])), 1);
assert("arrayContains(array of arrays, list)", arrayContains([[1, 2, 3]], icMk([1, 2, 3])), 1);
assert("arrayFind(array of lists, list)", [icMk([1, 2, 3])].find(icMk([1, 2, 3])), 1);
assert("arraySlice member keeps working", serializeJSON([0, 1, 2].slice(2)), "[1,2]");

// ---- argumentCollection / invoke / each / loop ----
f = function() { return arrayLen(arguments); };
assert("argumentCollection=list spreads the elements", f(argumentCollection = l), 3);
assert("argumentCollection=set is one value", f(argumentCollection = icMk([5, 6], "java.util.LinkedHashSet")), 1);
assert("invoke(list, 'size', [])", invoke(l, "size", []), 3);
x = icMk([1]);
invoke(x, "add", [7]);
assert("invoke(list, 'add', [7]) changes the list", x.size(), 2);
assert("invoke(list, 'size') with no argument array", icThrown(function() { invoke(icMk([1]), "size"); }),
    "expression | No matching Method/Function for call with named arguments found");
n = 0;
each(l, function(v) { n += v; });
assert("each(list, fn)", n, 6);
n = 0;
loop array=l item="v" { n += v; }
assert("loop array=list", n, 6);

// ---- queries ----
assert("queryNew with a list of rows",
    serializeJSON(queryNew("a,b", "integer,integer", [icMk([1, 2]), icMk([3, 4])])),
    '{"COLUMNS":["a","b"],"DATA":[[1,2],[3,4]]}');
assert("queryNew with a list of column names", queryNew(icMk(["a", "b"])).columnList, "A,B");
assert("queryNew with a list of structs",
    serializeJSON(queryNew("a", "integer", icMk([{a: 1}, {a: 2}]))), '{"COLUMNS":["a"],"DATA":[[1],[2]]}');
q = queryNew("a,b", "integer,integer");
queryAddRow(q, icMk([1, 2]));
assert("queryAddRow(q, list)", serializeJSON(q), '{"COLUMNS":["a","b"],"DATA":[[1,2]]}');
q = queryNew("a", "integer", [[1], [2], [3]]);
queryAddColumn(q, "b", "integer", l);
assert("queryAddColumn(q, name, type, list)", serializeJSON(q),
    '{"COLUMNS":["a","b"],"DATA":[[1,1],[2,2],[3,3]]}');
q = queryNew("id", "integer", [[1], [2], [3]]);
assert("QoQ positional parameters as a list",
    queryExecute("select * from q where id = ?", icMk([2]), {dbtype: "query"}).recordCount, 1);
assert("QoQ named list parameter from a java list",
    queryExecute("select * from q where id in (:ids)", {ids: {value: icMk([1, 3]), list: true}}, {dbtype: "query"}).recordCount, 2);
assert("QoQ positional list parameter from a java list",
    queryExecute("select * from q where id in (?)", [{value: icMk([1, 3]), list: true}], {dbtype: "query"}).recordCount, 2);
assert("QoQ list parameter from a java Set is not expanded",
    queryExecute("select * from q where id in (:ids)", {ids: {value: icMk([1, 3], "java.util.HashSet"), list: true}}, {dbtype: "query"}).recordCount, 0);

// ---- types: a collection satisfies `array` ----
g = function(required array a) { return arrayLen(a); };
assert("array argument takes a list", g(l), 3);
assert("array argument takes a set", g(icMk([5, 6], "java.util.LinkedHashSet")), 2);
h = function() returntype="array" { return l; };
assert("array return type takes a list", arrayLen(h()), 3);
param name="icParamList" type="array" default=l;
assert("cfparam type=array takes a list", icParamList.size(), 3);
param name="icParamSet" type="array" default=icMk([5], "java.util.LinkedHashSet");
assert("cfparam type=array takes a set", icParamSet.size(), 1);
assertTrue("isValid array of a list", isValid("array", l));
assertFalse("isValid array of a set", isValid("array", icMk([5], "java.util.LinkedHashSet")));
assert("array argument still rejects a struct with named keys",
    left(icThrown(function() { g({a: 1}); }), 10), "expression");

// ---- member functions that change a list answer what they do on an array ----
function icRun(ctor, m, args) {
    var o = ctor();
    var r = evaluate("o.#m#(#args#)");
    return (isNull(r) ? "NULL" : (isSimpleValue(r) ? "S:" & r : "A:" & serializeJSON(r))) & " | after=" & serializeJSON(o);
}
// For each member: the result and the list afterwards, equal to a plain array's.
members = [["append", "9"], ["prepend", "9"], ["push", "9"], ["unshift", "9"], ["pop", ""], ["shift", ""],
    ["sort", "'numeric'"], ["deleteAt", "1"], ["insertAt", "1,9"], ["delete", "2"], ["deleteNoCase", "2"],
    ["set", "1,1,7"], ["swap", "1,2"], ["resize", "5"], ["clear", ""], ["removeDuplicates", ""],
    ["splice", "1,1"], ["merge", "[7]"], ["reverse", ""], ["slice", "2"], ["find", "2"], ["contains", "2"],
    ["first", ""], ["last", ""], ["len", ""], ["isEmpty", ""]];
for (mm in members) {
    lr = icRun(function() { return icMk([3, 2, 1, 2]); }, mm[1], mm[2]);
    ar = icRun(function() { return [3, 2, 1, 2]; }, mm[1], mm[2]);
    assert("list." & mm[1] & "(" & mm[2] & ") matches an array", lr, ar);
}
ml = icMk([3, 2, 1]);
ml = ml.append(4).append(5);
assert("a chained append keeps the list", ml.size() & ":" & ml.toString(), "5:[3, 2, 1, 4, 5]");
ml = icMk([2, 1]).sort("numeric");
assert("l = l.sort() keeps the list", ml.toString(), "[1, 2]");
ml = icMk([2, 1]).deleteAt(1);
assert("l = l.deleteAt() keeps the list", ml.size(), 1);
assert("removeDuplicates does not change the list", icMk([1, 1]).removeDuplicates().len() & ":" & icMk([1, 1]).size(), "1:2");
ml = icMk(["a"]);
assert("each answers the list", isNull(ml.each(function(v) {})), false);
assert("push answers the new length", icMk([1]).push(2), 2);
assert("pop answers the element", icMk([1, 2]).pop(), 2);
assert("BIF arrayAppend still answers true", arrayAppend(icMk([1]), 2), true);

suiteEnd();
</cfscript>
