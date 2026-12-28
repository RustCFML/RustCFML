<cfscript>
suiteBegin("Tag loops: grouped queries (cfloop group / cfoutput group), checked against Lucee 7.1.2");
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

<!--- ============ levels, adjacency, case, empty, cursor ============ --->
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept">D=#dept#:<cfloop>#name#,</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("cfloop group: one level, non-adjacent groups stay separate", r, "D=A:n1,n2,n3,;D=B:n4,n5,n6,;D=A:n7,;")>
<cfsavecontent variable="r"><cfoutput><cfoutput query="lgq" group="dept">D=#dept#:<cfoutput>#name#,</cfoutput>;</cfoutput></cfoutput></cfsavecontent>
<cfset assert("cfoutput group: one level", r, "D=A:n1,n2,n3,;D=B:n4,n5,n6,;D=A:n7,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept">D=#dept#:<cfloop group="team">T=#team#(<cfloop>#name#,</cfloop>)</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("cfloop group: two levels", r, "D=A:T=x(n1,n2,)T=y(n3,);D=B:T=x(n4,)T=y(n5,n6,);D=A:T=x(n7,);")>
<cfsavecontent variable="r"><cfoutput><cfoutput query="lgq" group="dept">D=#dept#:<cfoutput group="team">T=#team#(<cfoutput>#name#,</cfoutput>)</cfoutput>;</cfoutput></cfoutput></cfsavecontent>
<cfset assert("cfoutput group: two levels", r, "D=A:T=x(n1,n2,)T=y(n3,);D=B:T=x(n4,)T=y(n5,n6,);D=A:T=x(n7,);")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq3" group="a">A#a#{<cfloop group="b">B#b#[<cfloop group="c">C#c#(<cfloop>#v#,</cfloop>)</cfloop>]</cfloop>}</cfloop></cfoutput></cfsavecontent>
<cfset assert("cfloop group: three levels", r, "A1{Bp[Ci(r1,r2,)Cj(r3,)]Bq[Cj(r4,)]}A2{Bq[Ck(r5,)]}")>
<cfsavecontent variable="r"><cfoutput><cfoutput query="lgq3" group="a">A#a#{<cfoutput group="b">B#b#[<cfoutput group="c">C#c#(<cfoutput>#v#,</cfoutput>)</cfoutput>]</cfoutput>}</cfoutput></cfoutput></cfsavecontent>
<cfset assert("cfoutput group: three levels", r, "A1{Bp[Ci(r1,r2,)Cj(r3,)]Bq[Cj(r4,)]}A2{Bq[Ck(r5,)]}")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept">D=#dept#:<cfloop group="team">T=#team#/#name#;</cfloop>|</cfloop></cfoutput></cfsavecontent>
<cfset assert("inner group-only loop: once per sub-group, on its first row", r, "D=A:T=x/n1;T=y/n3;|D=B:T=x/n4;T=y/n5;|D=A:T=x/n7;|")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept"><cfloop group="team">#currentRow#:#team#;</cfloop>|</cfloop></cfoutput></cfsavecontent>
<cfset assert("currentRow in a group-only inner loop is the sub-group's first row", r, "1:x;3:y;|4:x;5:y;|7:x;|")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept">D=#dept#:<cfloop>#currentRow#/#lgq.currentRow#/#lgq.name#,</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("currentRow inside the inner body, bare and query-scoped", r, "D=A:1/1/n1,2/2/n2,3/3/n3,;D=B:4/4/n4,5/5/n5,6/6/n6,;D=A:7/7/n7,;")>
<cfset lgn = 0>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept"><cfloop><cfset lgn++></cfloop></cfloop></cfoutput></cfsavecontent>
<cfset assert("a counter in the inner body counts every row", lgn, 7)>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept">[<cfloop>.</cfloop>]</cfloop>after=#lgq.currentRow#</cfoutput></cfsavecontent>
<cfset assert("grouped loop leaves the query cursor on row 1", r, "[...][...][.]after=1")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgcase" group="g">G=#g#:<cfloop>#v#,</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("group compares case-insensitively by default", r, "G=a:1,2,;G=b:3,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgcase" group="g" groupCaseSensitive="true">G=#g#:<cfloop>#v#,</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("groupCaseSensitive splits a and A", r, "G=a:1,;G=A:2,;G=b:3,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgempty" group="dept">X<cfloop>Y</cfloop></cfloop>|<cfoutput query="lgempty" group="dept">X<cfoutput>Y</cfoutput></cfoutput></cfoutput></cfsavecontent>
<cfset assert("an empty query runs no group", r, "|")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept">#dept#:#name#;</cfloop>/<cfoutput query="lgq" group="dept">#dept#:#name#;</cfoutput></cfoutput></cfsavecontent>
<cfset assert("no inner block: once per group, on its first row", r, "A:n1;B:n4;A:n7;/A:n1;B:n4;A:n7;")>

<!--- ============ the window: startrow, endrow, maxrows ============ --->
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept" startrow="3"><cfloop>#name#,</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("startrow groups only the rows from there on", r, "n3,;n4,n5,n6,;n7,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept" startrow="2" endrow="6">D=#dept#:<cfloop>#name#,</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("startrow + endrow where endrow closes a group", r, "D=A:n2,n3,;D=B:n4,n5,n6,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept" endrow="2"><cfloop>#name#,</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("endrow inside a group: the group is finished (Lucee)", r, "n1,n2,n3,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept" endrow="3"><cfloop>#name#,</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("endrow on a group's last row", r, "n1,n2,n3,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept" endrow="4"><cfloop>#name#,</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("endrow on a group's first row: that group is visited whole", r, "n1,n2,n3,;n4,n5,n6,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept" endrow="99"><cfloop>#name#,</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("endrow past the end is the end", r, "n1,n2,n3,;n4,n5,n6,;n7,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept" endrow="5">D=#dept#:<cfloop group="team">T=#team#(<cfloop>#name#,</cfloop>)</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("endrow inside the second group, two levels: the whole dept group", r, "D=A:T=x(n1,n2,)T=y(n3,);D=B:T=x(n4,)T=y(n5,n6,);")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept" endrow="1">D=#dept#:<cfloop group="team">T=#team#(<cfloop>#name#,</cfloop>)</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("endrow=1, two levels: the whole first dept group", r, "D=A:T=x(n1,n2,)T=y(n3,);")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept" startrow="2" endrow="2"><cfloop>#name#,</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("startrow=endrow=2: the group row 2 is in, from row 2", r, "n2,n3,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept" maxrows="2"><cfloop>#name#,</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("cfloop maxrows inside a group finishes it too", r, "n1,n2,n3,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept" startrow="2" maxrows="2"><cfloop>#name#,</cfloop>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("cfloop startrow + maxrows", r, "n2,n3,;")>
<cfsavecontent variable="r"><cfoutput><cfoutput query="lgq" group="dept" startrow="3"><cfoutput>#name#,</cfoutput>;</cfoutput></cfoutput></cfsavecontent>
<cfset assert("cfoutput group honours startrow", r, "n3,;n4,n5,n6,;n7,;")>
<cfsavecontent variable="r"><cfoutput><cfoutput query="lgq" group="dept" maxrows="2"><cfoutput>#name#,</cfoutput>;</cfoutput></cfoutput></cfsavecontent>
<cfset assert("cfoutput group honours maxrows (and finishes the group)", r, "n1,n2,n3,;")>

<!--- ============ group="dept,team": a list is not two columns; both engines throw ============ --->
<cfset lgthrew = false>
<cfsavecontent variable="r"><cftry><cfoutput><cfoutput query="lgq" group="dept,team">#dept##team#:<cfoutput>#name#,</cfoutput>;</cfoutput></cfoutput><cfcatch type="any"><cfset lgthrew = true></cfcatch></cftry></cfsavecontent>
<cfset assert("cfoutput group=""dept,team"" throws", lgthrew, true)>
<cfset lgthrew = false>
<cfsavecontent variable="r"><cftry><cfoutput><cfloop query="lgq" group="dept,team">#dept##team#:<cfloop>#name#,</cfloop>;</cfloop></cfoutput><cfcatch type="any"><cfset lgthrew = true></cfcatch></cftry></cfsavecontent>
<cfset assert("cfloop group=""dept,team"" throws", lgthrew, true)>

<cfscript>
suiteEnd();
</cfscript>
