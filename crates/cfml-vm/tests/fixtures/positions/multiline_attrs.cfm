<cfset probe("ma_before")>
<cfparam name="url.x"
         default="1">
<cfset probe("ma_after_param")>
<cfif   1 EQ 1
    AND 2 EQ 2>
  <cfset probe("ma_in_if")>
</cfif>
<cfset probe("ma_last")>
