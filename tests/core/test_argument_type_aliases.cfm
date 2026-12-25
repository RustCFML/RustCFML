<cfscript>
suiteBegin("argument types: object, timestamp, variable_name");

function accepts( fn, v ) {
	try { fn( v ); return true; } catch ( any e ) { return false; }
}
function returns( fn ) {
	try { fn(); return true; } catch ( any e ) { return false; }
}
function takesObject( required object a ) { return 1; }
function takesTimestamp( required timestamp a ) { return 1; }
function takesVariableName( required variable_name a ) { return 1; }
object function givesObject() { return "x"; }
timestamp function givesTimestamp() { return "2026-01-02"; }
variable_name function givesVariableName() { return "x"; }

assertTrue( "object is any: string", accepts( takesObject, "x" ) );
assertTrue( "object is any: array", accepts( takesObject, [ 1 ] ) );
assertTrue( "object is any: struct", accepts( takesObject, {} ) );
assertTrue( "object as a return type", returns( givesObject ) );
assertTrue( "timestamp takes a date", accepts( takesTimestamp, now() ) );
assertTrue( "timestamp takes a date string", accepts( takesTimestamp, "2026-01-02" ) );
assertFalse( "timestamp rejects other text", accepts( takesTimestamp, "zz" ) );
assertTrue( "variable_name takes a name", accepts( takesVariableName, "x" ) );
assertFalse( "variable_name rejects other text", accepts( takesVariableName, "1 x" ) );
// Lucee casts these two for arguments only.
assertFalse( "timestamp as a return type", returns( givesTimestamp ) );
assertFalse( "variable_name as a return type", returns( givesVariableName ) );

suiteEnd();
</cfscript>
