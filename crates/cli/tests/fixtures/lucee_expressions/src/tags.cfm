<cfparam name="url.a" default="1">
<cfset s = {name: "n", items: [1], k: 2}>
<cfset t1 = url.a ? s.name : s.items[1]>
<cfset t2 = url.a and s.k and len(s.name)>
<cfif url.a and s.items[1]>
    <cfset t3 = {a: url.a ?: 1, b: [s.k]}>
</cfif>
<cfif url.a eq 1 or len(s.name & "x") gt 5>
    <cfset t4 = 1>
</cfif>
<cfset t5 = url.a
    ? s.name
    : "none">
