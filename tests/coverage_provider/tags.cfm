<cfset t = request.covN>
<cfif t gt 5>
big
<cfelseif t gt 2>
medium
<cfelse>
small
</cfif>
<cfloop from="1" to="#t#" index="i">
<cfset s = i>
</cfloop>
