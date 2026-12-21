<cfscript>
suiteBegin("deserializeJSON key order (insertion order, Lucee parity)");

function keysOf(s) {
    var out = [];
    for (var k in s) arrayAppend(out, k);
    return arrayToList(out);
}

s = deserializeJSON('{"kind":1,"arms":2,"zed":3,"Mid":4}');
assert("structKeyList is JSON text order", structKeyList(s), "kind,arms,zed,Mid");
assert("structKeyArray is JSON text order", arrayToList(structKeyArray(s)), "kind,arms,zed,Mid");
assert("for-in is JSON text order", keysOf(s), "kind,arms,zed,Mid");
ek = [];
structEach(s, function(k) { arrayAppend(ek, k); });
assert("structEach is JSON text order", arrayToList(ek), "kind,arms,zed,Mid");
assert("serializeJSON round trip keeps order", serializeJSON(s), '{"kind":1,"arms":2,"zed":3,"Mid":4}');
assert("double round trip keeps order", serializeJSON(deserializeJSON(serializeJSON(s))), '{"kind":1,"arms":2,"zed":3,"Mid":4}');

n = deserializeJSON('{"b":{"z":1,"y":2},"a":[{"q":1,"c":2}],"10":1,"2":2,"Bx":9}');
assert("nested top level", structKeyList(n), "b,a,10,2,Bx");
assert("nested object", structKeyList(n.b), "z,y");
assert("object inside array", structKeyList(n.a[1]), "q,c");

d = deserializeJSON('{"k":1,"a":2,"k":3}');
assert("duplicate key keeps first position", structKeyList(d), "k,a");
assert("duplicate key keeps last value", d.k, 3);

e = deserializeJSON('{}');
assertTrue("empty object is a struct", isStruct(e));
assert("empty object is empty", structCount(e), 0);

assert("lenient (unquoted keys) keeps order", structKeyList(deserializeJSON("{z:1,a:2,m:3}")), "z,a,m");

suiteEnd();
</cfscript>
