<cfset probe("bt_first")>
<!---
  a multi-line comment
  spanning several lines
--->
<cfset probe("bt_after_comment")>
<cfif probe("bt_if")>
  <cfset probe("bt_then")>
<cfelseif probe("bt_elseif")>
  <cfset probe("bt_elseif_body")>
<cfelse>
  <cfset probe("bt_else")>
</cfif>
<cfset probe("bt_last")>
