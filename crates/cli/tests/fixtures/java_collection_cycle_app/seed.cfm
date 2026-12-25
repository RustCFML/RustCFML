<cfscript>
// Garbage cycles that also point at a java.util list the server scope keeps.
function fill( l ) { for ( var i = 1; i <= 200; i++ ) { var a = { v : i }; a.kid = { p : i }; l.add( a ); } return l; }
server.shared = fill( createObject( "java", "java.util.ArrayList" ).init() );
server.view = createObject( "java", "java.util.Collections" ).unmodifiableList( fill( createObject( "java", "java.util.ArrayList" ).init() ) );
server.nested = createObject( "java", "java.util.ArrayList" ).init();
server.nested.add( fill( createObject( "java", "java.util.LinkedList" ).init() ) );
for ( j = 1; j <= 20000; j++ ) {
	c = {};
	c.self = c;
	c.l = server.shared;
	c.v = server.view;
	c.n = server.nested;
}
c = 0;
// A list only garbage holds must still go: nothing outside points at it.
for ( j = 1; j <= 2000; j++ ) { d = {}; d.l = createObject( "java", "java.util.ArrayList" ).init(); d.l.add( d ); }
d = 0;
writeOutput( "SEEDED" );
</cfscript>
