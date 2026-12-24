<cfscript>
suiteBegin("abstract/final bookkeeping stays out of user view; invoke() runs the instantiation checks");

// Instances of classes with final functions used to carry `__final_fns` (and
// `__abstract_pending`), whose values are absolute server paths, as ordinary
// keys: visible to structKeyList, structCount, for-in and serializeJSON.
function hasEngineKey( s ) {
	return findNoCase( "__final_fns", s ) > 0 || findNoCase( "__abstract_pending", s ) > 0;
}
function errOf( fn ) {
	try {
		fn();
	} catch ( any e ) {
		return { type: e.type, message: e.message };
	}
	return { type: "", message: "" };
}

for ( cn in [ "FinalParent", "FinalChildOk", "AbsChildImpl" ] ) {
	o = new "oop.fixtures.abstract_enforcement.#cn#"();
	assertFalse( cn & " : structKeyList has no engine key", hasEngineKey( structKeyList( o ) ) );
	assertFalse( cn & " : serializeJSON has no engine key", hasEngineKey( serializeJSON( o ) ) );
	assertFalse( cn & " : serializeJSON has no server path", findNoCase( "fixtures", serializeJSON( o ) ) > 0 );
	keys = "";
	for ( k in o ) { keys &= k & ","; }
	assertFalse( cn & " : for-in has no engine key", hasEngineKey( keys ) );
	assertFalse( cn & " : structKeyArray has no engine key", hasEngineKey( arrayToList( structKeyArray( o ) ) ) );
}
o = new oop.fixtures.abstract_enforcement.FinalParent();
assert( "structCount agrees with structKeyList", structCount( o ), listLen( structKeyList( o ) ) );
assertFalse( "structKeyExists does not see the engine key", structKeyExists( o, "__final_fns" ) );

// invoke()/cfinvoke by NAME skipped the checks `new` runs.
e = errOf( function() { return invoke( "oop.fixtures.abstract_enforcement.AbsChildNoImpl", "describe" ); } );
assertTrue( "invoke of a class with an unimplemented abstract function throws (" & e.message & ")", len( e.type ) > 0 );
e = errOf( function() { return invoke( "oop.fixtures.abstract_enforcement.AbsBase", "describe" ); } );
assertTrue( "invoke of an abstract component throws (" & e.message & ")", len( e.type ) > 0 );
assert( "invoke of a complete class still works", invoke( "oop.fixtures.abstract_enforcement.AbsChildImpl", "describe" ), "area=4" );
assert( "invoke of a final-bearing class still works", invoke( "oop.fixtures.abstract_enforcement.FinalChildOk", "locked" ), "locked" );

suiteEnd();
</cfscript>
