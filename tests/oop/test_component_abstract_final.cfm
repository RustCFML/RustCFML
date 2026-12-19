<cfscript>
suiteBegin("component: abstract and final are enforced (Lucee)");

// `abstract component {` and `final component {` used to parse as a separate
// expression statement followed by the component, so the modifier was thrown
// away: an abstract component could be instantiated and a final one extended.

function errorMessage( fn ) {
	try {
		fn();
	} catch ( any e ) {
		return e.message;
	}
	return "";
}

msg = errorMessage( function() { return new AbstractShapeProbe(); } );
assertTrue( "new on an abstract component throws (" & msg & ")", findNoCase( "cannot instantiate an abstract component", msg ) > 0 );

msg = errorMessage( function() { return createObject( "component", "AbstractShapeProbe" ); } );
assertTrue( "createObject on an abstract component throws (" & msg & ")", findNoCase( "cannot instantiate an abstract component", msg ) > 0 );

sq = new AbstractShapeProbeSquare();
assert( "a subclass of an abstract component can be instantiated", sq.area(), 4 );
assert( "and the abstract parent's methods see the override", sq.describe(), "shape of area 4" );

assert( "a final component can be instantiated", new FinalSealedProbe().v(), "sealed" );

msg = errorMessage( function() { return new FinalSealedProbeKid(); } );
assertTrue( "extending a final component throws (" & msg & ")", findNoCase( "cannot extend a final component", msg ) > 0 );

// A parent that cannot be found is an error a try/catch can contain. It used to
// unwind past the handler and end the request.
msg = errorMessage( function() { return new MissingParentProbe(); } );
assertTrue( "a missing parent is catchable (" & msg & ")", findNoCase( "NoSuchParentAnywhere", msg ) > 0 );

suiteEnd();
</cfscript>
