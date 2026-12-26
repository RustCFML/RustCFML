<cfset probe("nb_before")>
<cfsavecontent variable="sc">
  <cfset probe("nb_savecontent")>
  <cfif true>
    <cfset probe("nb_savecontent_if")>
  </cfif>
</cfsavecontent>
<cflock name="x" timeout="1">
  <cfset probe("nb_lock")>
</cflock>
<cftransaction>
  <cfset probe("nb_txn")>
</cftransaction>
<cfloop condition="false">
  <cfset probe("nb_while")>
</cfloop>
<cfloop from="1" to="2" index="i">
  <cfloop from="1" to="2" index="j">
    <cfset probe("nb_nested_loop")>
  </cfloop>
</cfloop>
<cfoutput>
  <cfloop from="1" to="2" index="k">
    <cfset probe("nb_out_loop")>
  </cfloop>
</cfoutput>
<cfsilent>
  <cfset probe("nb_silent")>
</cfsilent>
<cfset probe("nb_last")>
