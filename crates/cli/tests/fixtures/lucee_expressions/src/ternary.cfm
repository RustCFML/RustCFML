<cfparam name="url.a" default="1">
<cfparam name="url.b" default="0">
<cfparam name="url.c" default="1">
<!--- in a tag attribute: 7.0 leaves out the first (the alternate holds a decision), measures the second --->
<cfset t1 = url.c ? (url.a and url.b) : (url.b or url.a)>
<cfset t2 = url.c ? 1 : 2>
<cfif url.c ? (url.a and url.b) : (url.b or url.a)>
    <cfset t3 = 1>
</cfif>
