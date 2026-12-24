<cfscript>
function nsProbe() {
    a = javaCast( "null", "" );
    return ( isDefined( "a" ) ? "T" : "F" ) & ( structKeyExists( variables, "a" ) ? "T" : "F" );
}
before = nsProbe();
</cfscript>
<cfapplication name="rcfml_null_support_fixture" nullSupport="false">
<cfscript>
writeOutput( "before=" & before & " after=" & nsProbe() );
</cfscript>
