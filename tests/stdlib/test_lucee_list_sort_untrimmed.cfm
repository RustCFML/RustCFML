<cfscript>
suiteBegin("Lucee parity: listSort does not trim items");

// Probed against Lucee 7.1.2: items keep their padding and sort with it.
assert("listSort text keeps padding", listSort( "b, a ,c", "text" ), " a ,b,c");
assert("listSort text: leading space sorts first", listSort( " b,a, c", "text" ), " b, c,a");
assert("listSort textnocase keeps padding", listSort( "b, A ,c", "textnocase" ), " A ,b,c");
assert("listSort numeric keeps padding", listSort( " 3,1 ,2 ", "numeric" ), "1 ,2 , 3");
assert("listSort numeric desc keeps padding", listSort( " 3,1 ,2 ", "numeric", "desc" ), " 3,2 ,1 ");
assert("listSort custom delimiter", listSort( "b| a |c", "text", "asc", "|" ), " a |b|c");
assert("listSort: unpadded list unchanged behaviour", listSort( "c,a,b", "text" ), "a,b,c");
assert("listSort: member form", " b,a ".listSort( "text" ), " b,a ");
suiteEnd();
</cfscript>
