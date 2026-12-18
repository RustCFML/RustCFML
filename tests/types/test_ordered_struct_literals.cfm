<cfscript>
suiteBegin("Ordered struct literals");

indexes = [
    "idx_one": { "type": "btree", "fields": "name" },
    "idx_two": { "type": "btree", "fields": "created_at" }
];

assertTrue("bracketed key-value literal builds struct", structKeyExists(indexes, "idx_one"));
assert("bracketed key-value literal preserves member access", indexes.idx_two.fields, "created_at");

// Empty ordered struct literals: [:] and [=]
function emptyOrdered() {
    var s = [:];
    s["zeta"] = 1;
    s.alpha = 2;
    s["mid"] = 3;
    return s;
}
e = [:];
assertTrue("[:] is a struct", isStruct(e));
assertFalse("[:] is not an array", isArray(e));
assert("[:] starts empty", structCount(e), 0);
eq = [=];
assertTrue("[=] is a struct", isStruct(eq));
assert("[:] keeps insertion order", arrayToList(structKeyList(emptyOrdered()).listToArray(",")), "zeta,alpha,mid");
assert("[:] inside function serializes in order", serializeJSON(emptyOrdered()), '{"zeta":1,"alpha":2,"mid":3}');

suiteEnd();
</cfscript>
