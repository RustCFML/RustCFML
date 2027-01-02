<cfparam name="url.n" default="1">
<cfif url.n eq 0>
    <cfset a = 1>
<cfelseif url.n eq 1>
    <cfset a = 2>
<cfelse>
    <cfset a = 3>
</cfif>
<cfswitch expression="#url.n#">
    <cfcase value="1"><cfset b = 1></cfcase>
    <cfdefaultcase><cfset b = 2></cfdefaultcase>
</cfswitch>
<cfloop from="1" to="#url.n#" index="i">
    <cfset c = i>
</cfloop>
<cfif url.n eq 0>
    <cfset a = 1>
<cfelseif
    url.n eq 1
>
    <cfset a = 2>
</cfif>
