<cfscript>
// A java.util list that contains itself, reachable from a tracked struct that
// lives in server and application scope (GH #597). The cycle collector walks
// the struct at request end; it used to re-lock the list's Mutex and hang.
l = createObject( "java", "java.util.ArrayList" ).init();
l.add( l );
h = {};
h.list = l;
server.cycleHolder = h;
holder2 = {};
holder2.list = l;
server.cycleHolder2 = holder2;
writeOutput( "BUILT" );
</cfscript>
