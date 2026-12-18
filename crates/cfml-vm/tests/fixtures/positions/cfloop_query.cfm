<cfset q = queryNew("a","varchar",[["x"],["y"]])>
<cfset probe("lq_before")>
<cfloop query="q">
  <cfset probe("lq_body")>
</cfloop>
<cfset probe("lq_after")>
<cfloop from="1" to="3" index="i">
  <cfset probe("li_body")>
</cfloop>
<cfloop array="#[1,2]#" item="it">
  <cfset probe("la_body")>
</cfloop>
<cfset probe("lq_last")>
