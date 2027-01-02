<cfparam name="url.a" default="1">
<cfset n = {b: {c: {d: function(x, y) { return x + y; }}}, x: {y: 5}}>
<cfset t1 = url.a ? n.b
	.c
	.d(1,
		2) : n.x
	?.y>
<cfif url.a
	&& n.b
		.c
		.d(1, 2)>
	<cfset t2 = 1>
</cfif>
<cfset t3 = url.e
	?: n.x
		.y>
