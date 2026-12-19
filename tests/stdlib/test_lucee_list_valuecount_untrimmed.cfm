<cfscript>
suiteBegin("Lucee parity: listValueCount does not trim items");

// Probed against Lucee 7.1.2: padding is part of the item.
assert("listValueCount: padded item does not match the bare needle", listValueCount( "a, B ,c", "B" ), 0);
assert("listValueCount: padded needle matches the padded item", listValueCount( "a, B ,c", " B " ), 1);
assert("listValueCount: counts only exact items", listValueCount( "a ,a, a,a", "a" ), 2);
assert("listValueCount stays case-sensitive", listValueCount( "a,A", "a" ), 1);
assert("listValueCountNoCase: padded item does not match the bare needle", listValueCountNoCase( "a, B ,c", "b" ), 0);
assert("listValueCountNoCase: padded needle matches the padded item", listValueCountNoCase( "a, B ,c", " b " ), 1);
assert("listValueCountNoCase: bare items match", listValueCountNoCase( "a,A,a ", "a" ), 2);
assert("listValueCount: multi-char delimiter set", listValueCount( "a ;a;a", "a", ";," ), 2);
assert("listValueCount: a tab is padding too", listValueCount( "a" & chr(9) & ",a", "a" ), 1);
assert("listValueCount: member form", "a, B ,c".listValueCount( "B" ), 0);
suiteEnd();
</cfscript>
