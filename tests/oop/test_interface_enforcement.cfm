<cfscript>
suiteBegin("interfaces: implementation enforced like an abstract parent (Lucee)");

// Verified on Lucee 7.1.2.191. An interface behaves like an abstract parent:
// a missing function is type=application with the abstract-parent wording, and
// the implementation's declaration must match the interface's.

function errOf( fn ) {
	try {
		fn();
	} catch ( any e ) {
		return { type: e.type, message: e.message, detail: e.detail };
	}
	return { type: "", message: "", detail: "" };
}
function assertAppError( label, e, fragment ) {
	assert( label & " : type", e.type, "application" );
	assertTrue( label & " : message has [" & fragment & "] (" & e.message & ")", findNoCase( fragment, e.message ) > 0 );
}

e = errOf( function() { return new oop.fixtures.abstract_enforcement.ImplMissing(); } );
assertAppError( "missing interface function", e, "does not implement the function [m1()] of the abstract component/interface" );
assertTrue( "names the interface file", findNoCase( "IOne.cfc", e.message ) > 0 );
assertFalse( "no longer the old wording", findNoCase( "required by interface", e.message ) > 0 );
assert( "detail is empty", e.detail, "" );

e = errOf( function() { return createObject( "component", "oop.fixtures.abstract_enforcement.ImplMissing" ); } );
assertAppError( "createObject", e, "does not implement the function [m1()]" );

assert( "complete implementation of an extended interface", new oop.fixtures.abstract_enforcement.ImplTwoFull().m2(), 2 );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ImplTwoMissesParentMethod(); } );
assertAppError( "missing function of the extended interface", e, "does not implement the function [m1()]" );
assertTrue( "names the declaring interface", findNoCase( "IOne.cfc", e.message ) > 0 );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ImplTwoMissesOwnMethod(); } );
assertAppError( "missing function of the extending interface", e, "does not implement the function [m2()]" );
assertTrue( "names the declaring interface", findNoCase( "ITwo.cfc", e.message ) > 0 );

assert( "interface function names match case-insensitively", new oop.fixtures.abstract_enforcement.ImplCaseInsensitive().m1(), "ci" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ImplPrivate(); } );
assertAppError( "a private implementation", e, "does not match the function declaration [m1()] of the abstract component/interface" );
assert( "a private implementation : detail", e.detail, "access [private] has to be at least [public]" );

// an inherited function from a concrete parent satisfies the interface
assert( "inherited concrete function satisfies the interface", new oop.fixtures.abstract_enforcement.ImplViaInherited().m1(), "inherited" );

// an abstract component may implement an interface without implementing it
assertTrue( "abstract component implementing an interface: child implementing the function", isObject( new oop.fixtures.abstract_enforcement.AbsImplementsChildOk() ) );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.AbsImplementsChildBad(); } );
assertAppError( "concrete child of it without the function", e, "does not implement the function [m1()] of the abstract component/interface" );
assertTrue( "names the interface", findNoCase( "IOne.cfc", e.message ) > 0 );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.AbsImplementsNothing(); } );
assertAppError( "the abstract component itself", e, "you cannot instantiate an abstract component" );

// signatures
assert( "matching typed implementation", new oop.fixtures.abstract_enforcement.ImplTypedOk().typed( 1 ), "ok" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ImplTypedBadReturn(); } );
assertAppError( "return type mismatch", e, "does not match the function declaration [typed(numeric x)] of the abstract component/interface" );
assert( "return type mismatch : detail", e.detail, "return type [numeric] does not match the abstract component/interface function return type [string]" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ImplTypedBadArgType(); } );
assertAppError( "argument type mismatch", e, "does not match the function declaration [typed(numeric x)]" );
assert( "argument type mismatch : detail", e.detail, "argument type [string] does not match the abstract component/interface function argument type [numeric]" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ImplTypedBadCount(); } );
assertAppError( "argument count mismatch", e, "does not match the function declaration [typed(numeric x)]" );
assert( "argument count mismatch : detail", e.detail, "not the same argument count" );

// generated accessors satisfy an interface; a property without accessors does not
assertTrue( "accessors=true generates the interface's getter/setter", isObject( new oop.fixtures.abstract_enforcement.ImplViaAccessors() ) );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ImplPropertyNoAccessors(); } );
assertAppError( "property without accessors", e, "does not implement the function [gettitle()]" );

// tag form: interfaces ARE enforced
assertTrue( "tag-form implementation", isObject( new oop.fixtures.abstract_enforcement.TagImplOk() ) );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.TagImplMissing(); } );
assertAppError( "tag-form missing function", e, "does not implement the function [need()] of the abstract component/interface" );

suiteEnd();
</cfscript>
