<cfscript>
suiteBegin("Tag loops: grouped queries, cfloop and cfoutput nested in each other (Lucee 7.1.2)");
// dept/team/name: A/x/n1 A/x/n2 A/y/n3 B/x/n4 B/y/n5 B/y/n6 A/x/n7 (A comes back at row 7: groups are runs of ADJACENT rows)
lgq = queryNew("dept,team,name", "varchar,varchar,varchar", [
    {dept: "A", team: "x", name: "n1"}, {dept: "A", team: "x", name: "n2"}, {dept: "A", team: "y", name: "n3"},
    {dept: "B", team: "x", name: "n4"}, {dept: "B", team: "y", name: "n5"}, {dept: "B", team: "y", name: "n6"},
    {dept: "A", team: "x", name: "n7"}
]);
lgq3 = queryNew("a,b,c,v", "varchar,varchar,varchar,varchar", [
    {a: "1", b: "p", c: "i", v: "r1"}, {a: "1", b: "p", c: "i", v: "r2"}, {a: "1", b: "p", c: "j", v: "r3"},
    {a: "1", b: "q", c: "j", v: "r4"}, {a: "2", b: "q", c: "k", v: "r5"}
]);
lgcase = queryNew("g,v", "varchar,varchar", [{g: "a", v: 1}, {g: "A", v: 2}, {g: "b", v: 3}]);
lgempty = queryNew("dept,name");
</cfscript>

<!--- ============ mixed nesting ============
     Lucee walks a group with the nested tag of the SAME kind as the grouped tag
     (a <cfloop> for a grouped <cfloop>, a <cfoutput> for a grouped <cfoutput>),
     wherever it stands in the body. A tag of the other kind is just itself: a
     <cfloop> with no loop form (bare, or with only group=) runs its body once, a
     <cfoutput group=> without query= is plain output. --->
<cfsavecontent variable="r"><cfoutput><cfoutput query="lgq" group="dept">D=#dept#:<cfloop>#name#,</cfloop>;</cfoutput></cfoutput></cfsavecontent>
<cfset assert("cfoutput group + inner bare cfloop: the loop runs once", r, "D=A:n1,;D=B:n4,;D=A:n7,;")>
<cfsavecontent variable="r"><cfoutput><cfoutput query="lgq" group="dept">D=#dept#:<cfloop group="team">T=#team#,</cfloop>;</cfoutput></cfoutput></cfsavecontent>
<cfset assert("cfoutput group + inner cfloop group=: the loop runs once", r, "D=A:T=x,;D=B:T=x,;D=A:T=x,;")>
<cfsavecontent variable="r"><cfoutput><cfoutput query="lgq" group="dept">D=#dept#:<cfloop group="team">T=#team#(<cfloop>#name#,</cfloop>)</cfloop>;</cfoutput></cfoutput></cfsavecontent>
<cfset assert("cfoutput group + cfloop group= + bare cfloop: both run once", r, "D=A:T=x(n1,);D=B:T=x(n4,);D=A:T=x(n7,);")>
<cfsavecontent variable="r"><cfoutput><cfoutput query="lgq" group="dept">D=#dept#:<cfloop group="team">T=#team#(<cfoutput>#name#,</cfoutput>)</cfloop>;</cfoutput></cfoutput></cfsavecontent>
<cfset assert("cfoutput group: the nested cfoutput walks the dept group even inside a cfloop", r, "D=A:T=x(n1,n2,n3,);D=B:T=x(n4,n5,n6,);D=A:T=x(n7,);")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept">D=#dept#:<cfoutput group="team">T=#team#(<cfloop>#name#,</cfloop>)</cfoutput>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("cfloop group: the nested cfloop walks the dept group even inside a cfoutput group=", r, "D=A:T=x(n1,n2,n3,);D=B:T=x(n4,n5,n6,);D=A:T=x(n7,);")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept">D=#dept#:<cfoutput group="team">T=#team#;</cfoutput>|</cfloop></cfoutput></cfsavecontent>
<cfset assert("cfloop group + cfoutput group= without query: plain output, once", r, "D=A:T=x;|D=B:T=x;|D=A:T=x;|")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept">D=#dept#:<cfoutput>#name#,</cfoutput>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("cfloop group + plain cfoutput: plain output, once", r, "D=A:n1,;D=B:n4,;D=A:n7,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept"><cfif dept eq "A">D=#dept#:<cfoutput>#name#,</cfoutput>;</cfif></cfloop></cfoutput></cfsavecontent>
<cfset assert("cfloop group + plain cfoutput inside a cfif", r, "D=A:n1,;D=A:n7,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept">D=#dept#:<cfif true><cfloop>#name#,</cfloop></cfif>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("the detail block may stand inside a cfif (cfloop)", r, "D=A:n1,n2,n3,;D=B:n4,n5,n6,;D=A:n7,;")>
<cfsavecontent variable="r"><cfoutput><cfoutput query="lgq" group="dept">D=#dept#:<cfif true><cfoutput>#name#,</cfoutput></cfif>;</cfoutput></cfoutput></cfsavecontent>
<cfset assert("the detail block may stand inside a cfif (cfoutput)", r, "D=A:n1,n2,n3,;D=B:n4,n5,n6,;D=A:n7,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept">D=#dept#:<cfoutput>#name#,</cfoutput><cfloop>#name#.</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("cfloop group: a plain cfoutput runs once, the bare cfloop walks the group", r, "D=A:n1,n1.n2.n3.;D=B:n4,n4.n5.n6.;D=A:n7,n7.;")>
<cfsavecontent variable="r"><cfoutput><cfoutput query="lgq" group="dept">D=#dept#:<cfloop query="lgq">#name#.</cfloop>;</cfoutput></cfoutput></cfsavecontent>
<cfset assert("cfoutput group + an unrelated cfloop query: a loop of its own", r, "D=A:n1.n2.n3.n4.n5.n6.n7.;D=B:n1.n2.n3.n4.n5.n6.n7.;D=A:n1.n2.n3.n4.n5.n6.n7.;")>

<!--- a bare cfloop, or one with group= only, is a once-through block anywhere --->
<cfsavecontent variable="r"><cfoutput><cfloop>x</cfloop>|<cfloop group="team">y</cfloop></cfoutput></cfsavecontent>
<cfset assert("bare cfloop and cfloop group= outside any group run once", r, "x|y")>
<cfsavecontent variable="r"><cfoutput><cfoutput query="lgq"><cfloop>#name#,</cfloop></cfoutput>|<cfoutput query="lgq"><cfloop group="team">#name#,</cfloop></cfoutput></cfoutput></cfsavecontent>
<cfset assert("bare cfloop inside a cfoutput query: once per row", r, "n1,n2,n3,n4,n5,n6,n7,|n1,n2,n3,n4,n5,n6,n7,")>

<cfscript>
suiteEnd();
</cfscript>
