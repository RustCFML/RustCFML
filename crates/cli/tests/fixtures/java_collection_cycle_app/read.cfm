<cfscript>
function bad( l ) {
	var n = l.size() == 200 ? 0 : 1000;
	for ( var i = 0; i < l.size(); i++ ) {
		var e = l.get( i );
		if ( !structKeyExists( e, "v" ) || !structKeyExists( e, "kid" ) || !structKeyExists( e.kid, "p" ) ) { n++; }
	}
	return n;
}
writeOutput( "BAD=#bad( server.shared )#,#bad( server.view )#,#bad( server.nested.get( 0 ) )#;" );
</cfscript>
