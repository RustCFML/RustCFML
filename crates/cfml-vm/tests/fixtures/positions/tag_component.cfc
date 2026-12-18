<cfcomponent>
  <cfset probe("tc_pseudo")>

  <cffunction name="go" returntype="any">
    <cfargument name="n" type="numeric" default="1">
    <cfset probe("tc_body")>
    <cfif n GT 0>
      <cfset probe("tc_then")>
    </cfif>
    <cfreturn probe("tc_return")>
  </cffunction>

  <cffunction name="other">
    <cfset probe("tc_other")>
  </cffunction>
</cfcomponent>
