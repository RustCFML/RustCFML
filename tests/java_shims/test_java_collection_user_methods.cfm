<cfscript>
// A component method named like a built-in array/type function (`isEmpty`,
// `arrayLen`, `len`, `isArray`) must receive a java.util collection argument. The
// collection-to-array rewrite of the built-ins used to run before the call was
// resolved to a user method, so with `security.disallowedFunctions` configured
// (which sends every call down the generic path; tests/.cfconfig.json sets it)
// the built-in answered instead of the method.
suiteBegin("java.util collections: a user method named like a built-in receives the collection");

function umMk(items) {
    var c = createObject("java", "java.util.ArrayList").init();
    for (var i in items) c.add(i);
    return c;
}
l = umMk([1, 2, 3]);
u = new java_shims.UserEmptyThing();
assert("user isEmpty(list)", u.isEmpty(l), "user-isEmpty:3");
assert("user arrayLen(list)", u.arrayLen(l), "user-arrayLen:3");
assert("user len(list)", u.len(l), "user-len:3");
assert("user isArray(list)", u.isArray(l), "user-isArray");


assert("an empty list reaches the user isEmpty", u.isEmpty(umMk([])), "user-isEmpty:0");
assert("the built-in still answers when no user method is involved", isEmpty(umMk([])), true);
assert("and for len", len(l), 3);

suiteEnd();
</cfscript>
