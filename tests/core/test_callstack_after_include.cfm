<cfscript>
// An include or custom tag must not drop its caller's frame from the call stack.
// (Each one used to remove a frame, so callStackGet() and tagContext lost the
// calling functions, one per template run.)
suiteBegin( "Call stack after cfinclude / custom tag" );

function csiNames() {
	var out = "";
	for ( var f in callStackGet() ) {
		if ( len( f.function ) && f.function != "csiNames" ) out = listAppend( out, lCase( f.function ) );
	}
	return out;
}
function csiCtxLen() { try { throw( type="csi", message="x" ); } catch ( any e ) { return arrayLen( e.tagContext ); } }

function csiInner() {
	var r = { before: csiNames(), ctxBefore: csiCtxLen() };
	include "callstack_include/noop.cfm";
	r.afterOne = csiNames();
	include "callstack_include/noop.cfm";
	include "callstack_include/noop.cfm";
	r.afterThree = csiNames();
	r.ctxAfter = csiCtxLen();
	cfmodule( template="callstack_include/tag.cfm" );
	r.afterTag = csiNames();
	r.tagCtx = variables.csiTagContextLen;
	r.tagStack = variables.csiTagStackLen;
	return r;
}
function csiMiddle() { var r = csiInner(); r.middleAfter = csiNames(); return r; }
function csiOuter() { var r = csiMiddle(); r.outerAfter = csiNames(); return r; }

csiR = csiOuter();
assertTrue( "stack names the three functions before any include", listFind( csiR.before, "csiinner" ) && listFind( csiR.before, "csimiddle" ) && listFind( csiR.before, "csiouter" ) );
assert( "same stack after one include", csiR.afterOne, csiR.before );
assert( "same stack after three includes", csiR.afterThree, csiR.before );
assert( "tagContext is as deep after the includes", csiR.ctxAfter, csiR.ctxBefore );
assert( "same stack after a custom tag that includes twice", csiR.afterTag, csiR.before );
assertTrue( "a function inside the tag sees the callers too", csiR.tagCtx >= csiR.ctxBefore );
assertTrue( "callStackGet inside the tag sees the callers", csiR.tagStack >= 3 );
assertTrue( "the caller's frame is gone after it returns", !listFind( csiR.middleAfter, "csiinner" ) && listFind( csiR.middleAfter, "csimiddle" ) );
assertTrue( "and the next one", !listFind( csiR.outerAfter, "csimiddle" ) && listFind( csiR.outerAfter, "csiouter" ) );

suiteEnd();
</cfscript>
