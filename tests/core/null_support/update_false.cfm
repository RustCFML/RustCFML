<cfscript>
// This folder's application has this.nullSupport = true; turn it off at runtime.
function nsProbe() {
    a = javaCast( "null", "" );
    return ( isDefined( "a" ) ? "T" : "F" ) & ( structKeyExists( variables, "a" ) ? "T" : "F" );
}
before = nsProbe();
application action="update" nullSupport=false;
writeOutput( "before=" & before & " after=" & nsProbe() );
</cfscript>
