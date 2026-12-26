<cfif thistag.executionMode eq "start">
    <cfparam name="request.btProbe" default="#structNew()#">
    <cfset request.btProbe[ attributes.label ] = reReplaceNoCase( getBaseTagList(), "(^|,)CF_RUNTEST$", "" )>
</cfif>
