<cfscript>
// `a` is a null: defined only when nullSupport is on.
function nsProbe() {
    a = javaCast( "null", "" );
    return ( isDefined( "a" ) ? "T" : "F" ) & ( structKeyExists( variables, "a" ) ? "T" : "F" );
}
</cfscript>
