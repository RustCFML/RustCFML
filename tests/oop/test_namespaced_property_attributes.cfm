<cfscript>
// A property attribute may be namespaced (`ns:name`), in script and in tags.
// Lucee keeps the whole `ns:name` as the metadata key (Preside's data API
// annotates objects this way).
suiteBegin( "namespaced property attributes" );

function props( name ) {
	var out = {};
	for ( var p in getComponentMetadata( name ).properties ) out[ p.name ] = p;
	return out;
}

s = props( "ns_attributes.ScriptProps" );
assert( "script: quoted value", s.a[ "ns:x" ], "1" );
assert( "script: boolean value", s.b[ "ns:y" ], "true" );
assert( "script: no value", s.c[ "ns:z" ], "" );
assert( "script: before name=", s.d[ "ns:w" ], "2" );
assert( "script: unquoted value", s.e[ "ns:v" ], "plain" );
assert( "script: hyphenated name", s.e[ "data-x" ], "2" );
assert( "script: two namespaces", s.f[ "dataapirenderer:myapi" ] & "," & s.f[ "dataapienabled:myapi" ], "plaintext,false" );

t = props( "ns_attributes.TagProps" );
assert( "tag: quoted value", t.a[ "ns:x" ], "1" );
assert( "tag: boolean value", t.b[ "ns:y" ], "true" );
assert( "tag: unquoted value", t.c[ "ns:z" ], "plain" );
assert( "tag: two namespaces", t.d[ "dataapirenderer:myapi" ] & "," & t.d[ "dataapienabled:myapi" ], "plaintext,false" );
assert( "tag: the plain attribute next to them", t.d.type, "string" );
assert( "tag: hyphenated name", t.e[ "data-x" ], "2" );

suiteEnd();
</cfscript>
