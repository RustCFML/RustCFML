<cfscript>
// A <cffunction> attribute whose name has a namespace (`rest:uri`) or a hyphen
// (`data-x`) is kept under its whole name in the function metadata, as on Lucee.
suiteBegin( "cffunction attributes with a namespaced or hyphenated name" );

function fnMeta( name ) {
	for ( var f in getComponentMetadata( "NamespacedFunctionAttrProbe" ).functions ) {
		if ( f.name == arguments.name ) return f;
	}
	return {};
}

g = fnMeta( "g" );
assert( "namespaced, quoted", g[ "fn:tag" ], "v" );
assert( "two colons", g[ "one:two:three" ], "deep" );
assert( "hyphenated", g[ "data-x" ], "2" );
assert( "namespaced, unquoted", g[ "ns:flag" ], "true" );
assert( "plain attribute between them", g.hint, "h" );
assert( "access and return type still read", g.access & "/" & g.returntype, "public/string" );
assert( "argument attribute", g.parameters[ 1 ][ "arg:ns" ], "q" );

k = fnMeta( "k" );
assert( "two attributes in one namespace", k[ "rest:uri" ] & " " & k[ "rest:verb" ], "/k/{id} get" );
assert( "attribute after them", k.tail, "t" );

o = new NamespacedFunctionAttrProbe();
assert( "the functions still run", o.g() & o.k(), "gk" );
assert( "getMetadata of the function", getMetadata( o.g )[ "fn:tag" ], "v" );

suiteEnd();
</cfscript>
