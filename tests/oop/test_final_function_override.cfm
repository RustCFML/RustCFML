<cfscript>
suiteBegin("final functions cannot be overridden (Lucee)");

// Verified on Lucee 7.1.2.191: the check runs when the child is loaded, and it
// applies to every access level. Messages embed paths, so assertions use stable
// fragments and the exception type.

function errOf( fn ) {
	try {
		fn();
	} catch ( any e ) {
		return { type: e.type, message: e.message, detail: e.detail };
	}
	return { type: "", message: "", detail: "" };
}
function assertFinalError( label, e, fnName ) {
	assert( label & " : type", e.type, "application" );
	assertTrue( label & " : message (" & e.message & ")", findNoCase( "the function [" & fnName & "] from component [", e.message ) > 0 && findNoCase( "tries to override a final method with the same name from component [", e.message ) > 0 );
	assertTrue( label & " : names the declaring parent", findNoCase( "FinalParent.cfc", e.message ) > 0 );
	assert( label & " : detail", e.detail, "" );
}

assert( "a final function is callable on the parent", new oop.fixtures.abstract_enforcement.FinalParent().locked(), "locked" );
child = new oop.fixtures.abstract_enforcement.FinalChildOk();
assert( "a child may add and override NON-final functions", child.open() & "/" & child.other(), "open2/other" );
assert( "and still inherits the final function", child.locked(), "locked" );

e = errOf( function() { return new oop.fixtures.abstract_enforcement.FinalChildOverrides(); } );
assertFinalError( "override of a final function", e, "LOCKED" );
assertTrue( "the message names the overriding child", findNoCase( "FinalChildOverrides.cfc", e.message ) > 0 );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.FinalChildOverridesCase(); } );
assertFinalError( "override with a different case", e, "LOCKED" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.FinalChildOverridesTyped(); } );
assertFinalError( "override of `public final string function`", e, "LOCKEDTYPED" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.FinalChildOverridesPrivate(); } );
assertFinalError( "override of a final private function", e, "LOCKEDPRIVATE" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.FinalGrandChild(); } );
assertFinalError( "override two levels down", e, "LOCKED" );
e = errOf( function() { return createObject( "component", "oop.fixtures.abstract_enforcement.FinalChildOverrides" ); } );
assertFinalError( "createObject", e, "LOCKED" );
e = errOf( function() { return getComponentMetadata( "oop.fixtures.abstract_enforcement.FinalChildOverrides" ); } );
assertFinalError( "getComponentMetadata", e, "LOCKED" );

// an ABSTRACT parent's final function
e = errOf( function() { return new oop.fixtures.abstract_enforcement.FinalAbstractChild(); } );
assert( "override of a final function of an abstract parent : type", e.type, "application" );
assertTrue( "override of a final function of an abstract parent : message", findNoCase( "tries to override a final method with the same name from component [", e.message ) > 0 );

// an abstract child re-declaring the final function as abstract
e = errOf( function() { return new oop.fixtures.abstract_enforcement.AbsRedeclaresFinalOverrides(); } );
assertFinalError( "concrete grandchild overriding the re-declared final function", e, "LOCKED" );
assert( "the bodyless re-declaration does not shadow the final function", new oop.fixtures.abstract_enforcement.AbsRedeclaresFinalKeeps().locked(), "locked" );

// a concrete child may implement an abstract function as final
assert( "final implementation of an abstract function", new oop.fixtures.abstract_enforcement.FinalImplOfAbstract().f(), "final impl" );

// --- the documented `modifier="final"` attribute form (tag and script) ----------------
assert( "final modifier function callable (tag)", new oop.fixtures.abstract_enforcement.ModTagFinalFn().locked(), "locked" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ModTagFinalFnChild(); } );
assert( "override of a tag modifier=final function : type", e.type, "application" );
assertTrue( "override of a tag modifier=final function : message", findNoCase( "the function [LOCKED] from component [", e.message ) > 0 && findNoCase( "tries to override a final method", e.message ) > 0 );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ModScriptFinalFnChild(); } );
assert( "override of a script modifier=final function : type", e.type, "application" );
assertTrue( "override of a script modifier=final function : message", findNoCase( "the function [LOCKED] from component [", e.message ) > 0 && findNoCase( "tries to override a final method", e.message ) > 0 );
assert( "tag final component instantiates", new oop.fixtures.abstract_enforcement.ModTagFinalComponent().g(), "g" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ModTagFinalComponentChild(); } );
assert( "extending <cfcomponent modifier=final> : type", e.type, "application" );
assertTrue( "extending <cfcomponent modifier=final> : message", findNoCase( "you cannot extend a final component", e.message ) > 0 );
assert( "script final component instantiates", new oop.fixtures.abstract_enforcement.ModScriptFinalComponent().g(), "g" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ModScriptFinalComponentChild(); } );
assertTrue( "extending component modifier=final", findNoCase( "you cannot extend a final component", e.message ) > 0 );
assert( "extending component modifier=final : type", e.type, "application" );
assertTrue( "getComponentMetadata final=true", getComponentMetadata( "oop.fixtures.abstract_enforcement.ModScriptFinalComponent" ).final );
meta = getComponentMetadata( "oop.fixtures.abstract_enforcement.ModScriptFinalFn" );
assert( "function modifier=final reports modifier final", meta.functions[ 1 ].modifier, "final" );

suiteEnd();
</cfscript>
