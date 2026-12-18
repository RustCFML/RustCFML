<cfset probe("co_before")>
<cfoutput>
  text #now()# more
  <cfset probe("co_inside")>
  <cfif true>
    <cfset probe("co_nested")>
  </cfif>
</cfoutput>
<cfset probe("co_after")>
