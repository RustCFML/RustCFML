<cftry><cfset a = 1><cfcatch type="any"><cfset a = 2></cfcatch><cffinally><cfset a = 3></cffinally></cftry>
<cfloop condition="a lt 3"><cfset a++></cfloop>
<cfloop array="#[1]#" item="q"><cfset a = q></cfloop>
<cfif a><cfset b = 1><cfelse></cfif>
