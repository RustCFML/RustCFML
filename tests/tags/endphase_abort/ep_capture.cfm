<cfif thistag.executionMode eq "start"><cfoutput>S|</cfoutput></cfif><cfif thistag.executionMode eq "end"><cfsavecontent variable="v">CAPTURED|<cfabort></cfsavecontent></cfif>
