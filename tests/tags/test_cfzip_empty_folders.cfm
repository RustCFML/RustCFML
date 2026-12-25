<cfscript>
suiteBegin("cfzip keeps empty folders (GH ##614)");

base614 = getTempDirectory() & "/gh614_" & createUUID();
for ( d in [ "src/sub", "src/deep/er/empty", "src/logs", "flat/empty", "none" ] ) {
	directoryCreate( base614 & "/" & d, true );
}
fileWrite( base614 & "/src/a.txt", "a" );
fileWrite( base614 & "/flat/f.txt", "f" );
fileWrite( base614 & "/src/sub/b.txt", "b" );
fileWrite( base614 & "/src/logs/n.log", "n" );

function namesIn( file ) {
	cfzip( action="list", name="local.q", file=arguments.file, showDirectory=true );
	var seen = {};
	for ( var row in local.q ) { seen[ row.name ] = true; }
	var names = structKeyArray( seen );
	arraySort( names, "textnocase" );
	return lCase( arrayToList( names, " " ) );
}
function zipOf( attrs ) {
	var target = base614 & "/" & createUUID() & ".zip";
	var all = { action: "zip", file: target, overwrite: true };
	structAppend( all, arguments.attrs );
	cfzip( attributeCollection=all );
	return target;
}

z614 = zipOf( { source: base614 & "/src" } );
assert( "a nested empty folder gets an entry, others do not", namesIn( z614 ),
	"a.txt deep/er/empty/ logs/n.log sub/b.txt" );
assert( "a top-level empty folder", namesIn( zipOf( { source: base614 & "/flat" } ) ), "empty/ f.txt" );
assert( "under a prefix", namesIn( zipOf( { source: base614 & "/src", prefix: "p/q" } ) ),
	"p/q/a.txt p/q/deep/er/empty/ p/q/logs/n.log p/q/sub/b.txt" );
assert( "a folder whose files are all filtered out counts as empty",
	namesIn( zipOf( { source: base614 & "/src", filter: "*.txt" } ) ),
	"a.txt deep/er/empty/ logs/ sub/b.txt" );
assert( "recurse=false looks at no subfolder", namesIn( zipOf( { source: base614 & "/src", recurse: false } ) ), "a.txt" );
assert( "an empty source folder with a prefix", namesIn( zipOf( { source: base614 & "/none", prefix: "p" } ) ), "p/" );

cfzip( action="unzip", file=z614, destination=base614 & "/out" );
assertTrue( "unzip brings the empty folder back", directoryExists( base614 & "/out/deep/er/empty" ) );

// Lucee loses an empty folder that directly follows a nested empty one.
if ( isRustCFML() ) {
	directoryCreate( base614 & "/src/empty" );
	assert( "empty folders side by side are all kept", namesIn( zipOf( { source: base614 & "/src" } ) ),
		"a.txt deep/er/empty/ empty/ logs/n.log sub/b.txt" );
}

directoryDelete( base614, true );
suiteEnd();
</cfscript>
