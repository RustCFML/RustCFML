<cfscript>
include "probe.cfm";
before = nsProbe();
</cfscript>
<cfapplication name="rcfml_null_support_update_fixture" nullSupport="true">
<cfscript>
writeOutput( "before=" & before & " after=" & nsProbe() );
</cfscript>
