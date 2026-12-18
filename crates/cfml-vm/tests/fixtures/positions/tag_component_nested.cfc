<cfcomponent output="false">

  <cffunction name="a" access="public">
    <cfargument name="x" required="false">
    <cfloop from="1" to="2" index="i">
      <cfset probe("tn_loop")>
    </cfloop>
    <cftry>
      <cfset probe("tn_try")>
      <cfcatch>
        <cfset probe("tn_catch")>
      </cfcatch>
    </cftry>
    <cfreturn probe("tn_return")>
  </cffunction>

  <cfscript>
    function b() {
      probe("tn_script_fn");
    }
  </cfscript>

  <cffunction name="c">
    <cfset probe("tn_c")>
  </cffunction>

</cfcomponent>
