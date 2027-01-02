<cffunction name="f" output="true"><cfsavecontent variable="local.v">FN|<cfabort></cfsavecontent></cffunction><cfif thistag.executionMode eq "end"><cfset f()></cfif>
