<cfscript>
suiteBegin("abstract functions: enforced at instantiation, signatures checked, metadata modifier (Lucee)");

// Lucee checks a component's abstract functions when it is LOADED, so `new`,
// `createObject("component")` and getComponentMetadata() all raise the error.
// Verified on Lucee 7.1.2.191. Messages embed absolute paths, so assertions use
// the stable fragments and the exception type.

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

// --- a concrete child must implement every abstract function --------------------
assert( "child implementing the abstract function instantiates", new oop.fixtures.abstract_enforcement.AbsChildImpl().area(), 4 );
assert( "the abstract parent's concrete method sees the child's implementation", new oop.fixtures.abstract_enforcement.AbsChildImpl().describe(), "area=4" );

e = errOf( function() { return new oop.fixtures.abstract_enforcement.AbsChildNoImpl(); } );
assertAppError( "child without the implementation", e, "does not implement the function [area()] of the abstract component/interface" );
assertTrue( "the message names the parent file", findNoCase( "AbsBase.cfc", e.message ) > 0 );
assert( "detail is empty", e.detail, "" );

e = errOf( function() { return createObject( "component", "oop.fixtures.abstract_enforcement.AbsChildNoImpl" ); } );
assertAppError( "createObject of the child without the implementation", e, "does not implement the function [area()]" );

// an abstract component itself still cannot be instantiated, and is not "invalid"
e = errOf( function() { return new oop.fixtures.abstract_enforcement.AbsBase(); } );
assertAppError( "instantiating an abstract component", e, "you cannot instantiate an abstract component" );
assertTrue( "getComponentMetadata of the abstract component itself works", isStruct( getComponentMetadata( "oop.fixtures.abstract_enforcement.AbsBase" ) ) );

// abstract functions are matched case-insensitively
assert( "abstract DoIt implemented as DOIT", new oop.fixtures.abstract_enforcement.CaseChildOk().doit(), "ci" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.CaseChildMissing(); } );
assertAppError( "missing DoIt is reported lower-cased", e, "does not implement the function [doit()]" );

// `this.hook()` from an inherited method reaches the implementation
assert( "this.abstractFn() dispatches to the child", new oop.fixtures.abstract_enforcement.AbsViaThisChild().run(), "hooked" );

// --- multi-level inheritance ------------------------------------------------------
assert( "abstract grandparent + abstract parent implementing some + leaf implementing the rest", new oop.fixtures.abstract_enforcement.LeafComplete().secondFn(), "second" );
assert( "inherited concrete method", new oop.fixtures.abstract_enforcement.LeafComplete().concrete(), "gp" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.LeafMissesSecond(); } );
assertAppError( "leaf missing the grandparent's secondFn", e, "does not implement the function [secondfn()]" );
assertTrue( "names the declaring grandparent", findNoCase( "GrandAbs.cfc", e.message ) > 0 );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.LeafMissesFirst(); } );
assertAppError( "leaf missing firstFn that the middle level would have implemented", e, "does not implement the function [firstfn()]" );
assert( "super.concrete() still reaches the concrete parent method", new oop.fixtures.abstract_enforcement.LeafCallsSuperConcrete().concrete(), "leaf-gp" );

// --- abstract function in a component that is not abstract -------------------------
e = errOf( function() { return new oop.fixtures.abstract_enforcement.NonAbstractWithAbstractFn(); } );
assertAppError( "abstract function without body in a concrete component", e, "the abstract function [F] is not allowed within the no abstract component" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.NonAbstractWithAbstractBody(); } );
assertAppError( "abstract function WITH a body in a concrete component", e, "the abstract function [F] is not allowed within the no abstract component" );
e = errOf( function() { return getComponentMetadata( "oop.fixtures.abstract_enforcement.NonAbstractWithAbstractFn" ); } );
assertAppError( "getComponentMetadata of it throws too", e, "is not allowed within the no abstract component" );
// an abstract component may give its abstract function a body: still not instantiable
e = errOf( function() { return new oop.fixtures.abstract_enforcement.AbsWithBody(); } );
assertAppError( "abstract component with an abstract function that has a body", e, "you cannot instantiate an abstract component" );

// --- the child's declaration must match the abstract one ----------------------------
assert( "identical declaration", new oop.fixtures.abstract_enforcement.SigC_ok().f( 1 ), "ok" );
assert( "a wider access is fine (abstract private, child public)", new oop.fixtures.abstract_enforcement.SigC_okAccessWider().f(), "ok" );
assert( "remote satisfies a public declaration", new oop.fixtures.abstract_enforcement.SigC_okRemote().f(), "ok" );
assert( "a default value on the argument is not part of the signature", new oop.fixtures.abstract_enforcement.SigC_okDefault().f(), "ok" );

function sigError( name ) {
	return errOf( function() { return createObject( "component", "oop.fixtures.abstract_enforcement.SigC_" & name ); } );
}
function assertMismatch( name, detail, childSig, parentSig ) {
	var e = sigError( name );
	assertAppError( name, e, "does not match the function declaration [" & parentSig & "] of the abstract component/interface" );
	assertTrue( name & " : names the child function [" & childSig & "]", findNoCase( "function [" & childSig & "] of component", e.message ) > 0 );
	assert( name & " : detail", e.detail, detail );
}
assertMismatch( "accessPrivate", "access [private] has to be at least [public]", "f()", "f()" );
assertMismatch( "accessPackage", "access [package] has to be at least [public]", "f()", "f()" );
assertMismatch( "returnType", "return type [numeric] does not match the abstract component/interface function return type [string]", "f(numeric x)", "f(numeric x)" );
assertMismatch( "returnAny", "return type [any] does not match the abstract component/interface function return type [string]", "f(numeric x)", "f(numeric x)" );
assertMismatch( "returnDefault", "return type [string] does not match the abstract component/interface function return type [any]", "f()", "f()" );
assertMismatch( "argCountMore", "not the same argument count", "f(numeric x, string y)", "f(numeric x)" );
assertMismatch( "argCountLess", "not the same argument count", "f()", "f(numeric x)" );
assertMismatch( "argType", "argument type [string] does not match the abstract component/interface function argument type [numeric]", "f(string x)", "f(numeric x)" );
assertMismatch( "argTypeAny", "argument type [any] does not match the abstract component/interface function argument type [numeric]", "f(any x)", "f(numeric x)" );
assertMismatch( "argName", "argument name [z] does not match the abstract component/interface function argument name [x]", "f(numeric z)", "f(numeric x)" );

e = sigError( "argRequired" );
assertAppError( "child argument not required", e, "does not match the function declaration" );
assert( "child argument not required : detail", e.detail, "argument [x] should be required" );
e = sigError( "argNotRequired" );
assertAppError( "child argument required but abstract's is not", e, "does not match the function declaration" );
assert( "child argument required : detail", e.detail, "argument [x] should not be required" );

// --- metadata: function-level `modifier` -------------------------------------------
function fnMeta( meta, name ) {
	for ( var f in meta.functions ) {
		if ( f.name == name ) return f;
	}
	return {};
}
am = getComponentMetadata( "oop.fixtures.abstract_enforcement.MetaAbs" );
assert( "component-level abstract", am.abstract, true );
assert( "modifier of an abstract function", fnMeta( am, "a" ).modifier, "abstract" );
assert( "modifier of a final function", fnMeta( am, "b" ).modifier, "final" );
assert( "modifier of a plain function is the empty string", fnMeta( am, "c" ).modifier, "" );
assert( "modifier of a plain public function", fnMeta( am, "d" ).modifier, "" );
assertFalse( "no separate abstract key on a script function", structKeyExists( fnMeta( am, "a" ), "abstract" ) );
assertFalse( "no separate final key on a script function", structKeyExists( fnMeta( am, "b" ), "final" ) );
assert( "a child's own implementation has an empty modifier", fnMeta( getComponentMetadata( "oop.fixtures.abstract_enforcement.MetaChild" ), "a" ).modifier, "" );
inst = getMetadata( new oop.fixtures.abstract_enforcement.MetaChild() );
assert( "getMetadata(instance): the parent's abstract declaration keeps its modifier", fnMeta( inst.extends, "a" ).modifier, "abstract" );
assert( "getMetadata(instance): the parent's final function", fnMeta( inst.extends, "b" ).modifier, "final" );
assert( "getMetadata(instance): modifier of an implementation", fnMeta( inst, "a" ).modifier, "" );


// --- the documented `modifier="abstract"` attribute form (tag and script) -------------
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ModTagAbstract(); } );
assertAppError( "<cfcomponent modifier=abstract> cannot be instantiated", e, "you cannot instantiate an abstract component" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ModTagAbstractChildNoImpl(); } );
assertAppError( "tag child without the modifier=abstract function", e, "does not implement the function [needed()] of the abstract component/interface" );
assert( "tag child implementing it", new oop.fixtures.abstract_enforcement.ModTagAbstractChildOk().needed(), "tag impl" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ModTagAbstractFnInConcrete(); } );
assertAppError( "tag modifier=abstract function in a concrete component", e, "the abstract function [NEEDED] is not allowed within the no abstract component" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ModScriptAbstract(); } );
assertAppError( "component modifier=abstract cannot be instantiated", e, "you cannot instantiate an abstract component" );
e = errOf( function() { return new oop.fixtures.abstract_enforcement.ModScriptAbstractChildNoImpl(); } );
assertAppError( "script child without the modifier=abstract function", e, "does not implement the function [needed()]" );
assert( "script child implementing it", new oop.fixtures.abstract_enforcement.ModScriptAbstractChildOk().needed(), "script impl" );
assert( "modifier=abstract on a tag function reports modifier abstract", fnMeta( getComponentMetadata( "oop.fixtures.abstract_enforcement.ModTagAbstract" ), "needed" ).modifier, "abstract" );
assert( "modifier=abstract on a script function reports modifier abstract", fnMeta( getComponentMetadata( "oop.fixtures.abstract_enforcement.ModScriptAbstract" ), "needed" ).modifier, "abstract" );
assert( "component modifier=abstract reports abstract=true", getComponentMetadata( "oop.fixtures.abstract_enforcement.ModScriptAbstract" ).abstract, true );

// `properties` is always an array, empty when nothing is declared
pm = getComponentMetadata( "oop.fixtures.abstract_enforcement.MetaPlain" );
assertTrue( "getComponentMetadata(x).properties exists with no properties", structKeyExists( pm, "properties" ) );
assertTrue( "and is an array", isArray( pm.properties ) );
assert( "and is empty", arrayLen( pm.properties ), 0 );
im = getMetadata( new oop.fixtures.abstract_enforcement.MetaPlain() );
assertTrue( "getMetadata(instance).properties exists with no properties", structKeyExists( im, "properties" ) && isArray( im.properties ) );
assert( "and one declared property is reported", arrayLen( getComponentMetadata( "oop.fixtures.abstract_enforcement.MetaWithProp" ).properties ), 1 );

// --- tag form: Lucee does not honour abstract="true" on <cffunction> -----------------
// (it surfaces as a plain attribute, and a child need not implement the function)
assertTrue( "tag-form abstract function: the child instantiates", isObject( new oop.fixtures.abstract_enforcement.TagAbsChildNoImpl() ) );

suiteEnd();
</cfscript>
