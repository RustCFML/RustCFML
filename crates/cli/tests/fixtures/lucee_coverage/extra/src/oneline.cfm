<cfset a = 1><cfif url.flag>yes<cfelse>no</cfif>
<cfif url.flag><cfset b = 1><cfelse><cfset b = 2></cfif>
<cfloop from="1" to="#url.n#" index="i"><cfset s = i></cfloop>
