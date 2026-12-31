<cfif thisTag.executionMode eq "start"><cfinclude template="noop.cfm"><cfinclude template="noop.cfm"><cfscript>
function csiThrower() { try { throw( type="csi", message="boom" ); } catch ( any e ) { return arrayLen( e.tagContext ); } }
caller.csiTagContextLen = csiThrower();
caller.csiTagStackLen = arrayLen( callStackGet() );
</cfscript></cfif>
