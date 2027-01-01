<cfscript>
// Lucee's map, filter, some, every and find pass over a null array element.
suiteBegin("Array iterators skip null elements");

function isnVisited(a, run) {
    request.isnSeen = [];
    arguments.run(arguments.a);
    return arrayToList(request.isnSeen);
}
isnA = [1, nullValue(), 3];
isnGap = [];
isnGap[1] = 1;
isnGap[3] = 3;

isnMap = function(v, i) { arrayAppend(request.isnSeen, i); return "x"; };
assert("member map calls for the defined positions", isnVisited(isnA, function(a) { a.map(isnMap); }), "1,3");
assert("arrayMap calls for the defined positions", isnVisited(isnA, function(a) { arrayMap(a, isnMap); }), "1,3");
assert("member map keeps the null", serializeJSON(isnA.map(function(v) { return "x"; })), '["x",null,"x"]');
assert("arrayMap keeps the null", serializeJSON(arrayMap(isnA, function(v) { return "x"; })), '["x",null,"x"]');
assert("a gap is a null too", serializeJSON(isnGap.map(function(v) { return "x"; })), '["x",null,"x"]');
assert("map drops a trailing null element", arrayLen([1, 3, nullValue()].map(function(v) { return v; })), 2);
assert("map of only nulls is empty", arrayLen([nullValue(), nullValue()].map(function(v) { return 1; })), 0);
assert("a null the function returns stays, even last", arrayLen([1, 2].map(function(v) { if (v < 2) return v; })), 2);
assert("member filter drops the null", serializeJSON(isnA.filter(function(v) { return true; })), "[1,3]");
assert("arrayFilter drops the null", serializeJSON(arrayFilter(isnA, function(v) { return true; })), "[1,3]");
assertFalse("some never sees a null", isnA.some(function(v) { return isNull(arguments.v); }));
assertFalse("arraySome never sees a null", arraySome(isnA, function(v) { return isNull(arguments.v); }));
assertTrue("every never sees a null", isnA.every(function(v) { return !isNull(arguments.v); }));
assertTrue("arrayEvery never sees a null", arrayEvery(isnA, function(v) { return !isNull(arguments.v); }));
assert("find passes over a null", [nullValue(), 2].find(function(v) { return true; }), 2);
assert("arrayFind passes over a null", arrayFind([nullValue(), 2], function(v) { return true; }), 2);
assert("findAll keeps the positions", serializeJSON(isnA.findAll(function(v) { return true; })), "[1,3]");
assert("arrayFindAll keeps the positions", serializeJSON(arrayFindAll(isnA, function(v) { return true; })), "[1,3]");
assert("arrayContains passes over a null", arrayContains([nullValue(), 2], function(v) { return true; }), 2);

// every over nothing but nulls is false on Lucee, though over an empty array it is true
assertFalse("every of only nulls is false", [nullValue()].every(function(v) { return true; }));
assertFalse("arrayEvery of only nulls is false", arrayEvery([nullValue(), nullValue()], function(v) { return true; }));
assertTrue("every of an empty array is true", [].every(function(v) { return false; }));
assertTrue("arrayEvery of an empty array is true", arrayEvery([], function(v) { return false; }));
assertTrue("every with a null beside a value", [nullValue(), 1].every(function(v) { return true; }));

// each and reduce do visit it, as on Lucee
assert("each visits every position", isnVisited(isnA, function(a) { a.each(function(v, i) { arrayAppend(request.isnSeen, i); }); }), "1,2,3");
assert("reduce visits every position", isnA.reduce(function(c, v) { return c + 1; }, 0), 3);

suiteEnd();
</cfscript>
