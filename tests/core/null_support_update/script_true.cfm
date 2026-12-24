<cfscript>
include "probe.cfm";
before = nsProbe();
application action="update" nullSupport=true;
writeOutput( "before=" & before & " after=" & nsProbe() );
</cfscript>
