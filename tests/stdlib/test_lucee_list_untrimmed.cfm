<cfscript>
suiteBegin("Lucee parity: list search does not trim items");

// Lucee never trims list items: the padding is part of the item. (Probed against
// Lucee 7.1.2; RustCFML used to trim each item before comparing.)
assert("listFind: padded item does not match the bare needle", listFind( "a, B ,c", "B" ), 0);
assert("listFind: padded needle matches the padded item", listFind( "a, B ,c", " B " ), 2);
assert("listFind: bare item matches", listFind( "a,B,c", "B" ), 2);
assert("listFind stays case-sensitive", listFind( "a,B", "b" ), 0);
assert("listFindNoCase: padded item does not match the bare needle", listFindNoCase( "a, B ,c", "b" ), 0);
assert("listFindNoCase: padded needle matches the padded item", listFindNoCase( "a, B ,c", " b " ), 2);
assert("listFindNoCase: bare item matches", listFindNoCase( "a,B,c", "b" ), 2);
assert("listContains: the needle can match the padding", listContains( "a, B ,c", "B " ), 2);
assert("listContains: plain substring", listContains( "a, B ,c", "B" ), 2);
assert("listContainsNoCase: the needle can match the padding", listContainsNoCase( "a, B ,c", "b " ), 2);
assert("member form agrees", "a, B ,c".listFind( " B " ), 2);
suiteEnd();
</cfscript>
