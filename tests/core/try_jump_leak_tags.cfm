<!--- tag form: <cfbreak> / <cfcontinue> inside <cftry> inside <cfloop> --->
<cfset request.s5log = []>
<cftry>
    <cfloop from="1" to="2" index="ti">
        <cftry>
            <cfif ti EQ 1><cfcontinue></cfif>
            <cfset L("b" & ti)>
        <cffinally>
            <cfset L("fin" & ti)>
        </cffinally>
        </cftry>
    </cfloop>
    <cfloop from="1" to="2" index="tj">
        <cftry>
            <cfbreak>
        <cfcatch type="any"><cfset L("inner-catch")></cfcatch>
        </cftry>
    </cfloop>
    <cfset L("after")>
    <cfset thrower()>
    <cfset L("NOT")>
<cfcatch type="any"><cfset L("outer")></cfcatch>
</cftry>
