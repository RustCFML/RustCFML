<cfset probe("sw_before")>
<cfswitch expression="#1#">
  <cfcase value="1">
    <cfset probe("sw_case1")>
  </cfcase>
  <cfdefaultcase>
    <cfset probe("sw_default")>
  </cfdefaultcase>
</cfswitch>
<cftry>
  <cfset probe("tr_body")>
  <cfcatch type="any">
    <cfset probe("tr_catch")>
  </cfcatch>
  <cffinally>
    <cfset probe("tr_finally")>
  </cffinally>
</cftry>
<cfset probe("sw_last")>
