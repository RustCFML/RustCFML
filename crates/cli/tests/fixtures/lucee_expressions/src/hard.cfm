<cfparam name="url.a" default="1">
<cfparam name="url.b" default="0">
<cfset x1 = url.a ? 1 : 2>
<cfif url.a and url.b>
    <cfset x2 = 1>
</cfif>
<cfif url.a or url.b and x1>
    <cfset x3 = 1>
</cfif>
<cfset x4 = url.a and url.b>
<cfset x5 = url.a ?: "d">
<cfset x6 = (url.a ? (url.b ? 1 : 2) : 3)>
<cfloop condition="x1 lt 3 and x1 gt 0"><cfset x1++></cfloop>
