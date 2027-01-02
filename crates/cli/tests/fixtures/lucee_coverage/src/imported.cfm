<cfimport taglib="lib" prefix="my">
<cfparam name="url.n" default="1">
<cfswitch expression="#url.n#">
    <cfcase value="1"><cfset a = 1></cfcase>
    <my:case><cfset a = 2></my:case>
    <cfdefaultcase><cfset a = 3></cfdefaultcase>
</cfswitch>
<cftry>
    <cfset a = 1>
    <cfcatch type="any"><cfset a = 2></cfcatch>
</cftry>
