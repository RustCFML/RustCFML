<cfscript>
suiteBegin("Lucee parity: listQualify does not trim items");

// Probed against Lucee 7.1.2: the qualifier wraps the item as written.
assert("listQualify keeps padding", listQualify( "a, B ,c", '"' ), '"a"," B ","c"');
assert("listQualify keeps leading and trailing spaces", listQualify( " a , b ", "'" ), "' a ',' b '");
assert("listQualify char keeps padding", listQualify( " a , b ", "'", ",", "char" ), "' a ',' b '");
assert("listQualify: unpadded list unchanged behaviour", listQualify( "a,b", "'" ), "'a','b'");
assert("listQualify: member form", "a, B ,c".listQualify( '"' ), '"a"," B ","c"');
suiteEnd();
</cfscript>
