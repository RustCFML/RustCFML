<cfscript>
suiteBegin("Script loop: grouped queries (loop query= group=), checked against Lucee 7.1.2");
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

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("D=" & dept & ":"); loop { writeOutput(name & ","); } writeOutput(";"); } }
assert("script loop group: outer group + bare detail loop (non-adjacent groups stay separate)", r, "D=A:n1,n2,n3,;D=B:n4,n5,n6,;D=A:n7,;");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("D=" & dept & ":"); loop group="team" { writeOutput("T=" & team & "("); loop { writeOutput(name & ","); } writeOutput(")"); } writeOutput(";"); } }
assert("script loop group: two levels", r, "D=A:T=x(n1,n2,)T=y(n3,);D=B:T=x(n4,)T=y(n5,n6,);D=A:T=x(n7,);");

savecontent variable="r" { loop query=lgq3 group="a" { writeOutput("A" & a & "{"); loop group="b" { writeOutput("B" & b & "["); loop group="c" { writeOutput("C" & c & "("); loop { writeOutput(v & ","); } writeOutput(")"); } writeOutput("]"); } writeOutput("}"); } }
assert("script loop group: three levels", r, "A1{Bp[Ci(r1,r2,)Cj(r3,)]Bq[Cj(r4,)]}A2{Bq[Ck(r5,)]}");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("D=" & dept & ":"); loop group="team" { writeOutput("T=" & team & "/" & name & ";"); } writeOutput("|"); } }
assert("inner group-only loop: once per sub-group, on its first row", r, "D=A:T=x/n1;T=y/n3;|D=B:T=x/n4;T=y/n5;|D=A:T=x/n7;|");

savecontent variable="r" { loop query=lgq group="dept" { loop group="team" { writeOutput(currentRow & ":" & team & ";"); } writeOutput("|"); } }
assert("currentRow in a group-only inner loop is the sub-group's first row", r, "1:x;3:y;|4:x;5:y;|7:x;|");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("D=" & dept & ":"); loop { writeOutput(currentRow & "/" & lgq.currentRow & "/" & lgq.name & ","); } writeOutput(";"); } }
assert("currentRow inside the detail body, bare and query-scoped", r, "D=A:1/1/n1,2/2/n2,3/3/n3,;D=B:4/4/n4,5/5/n5,6/6/n6,;D=A:7/7/n7,;");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("["); loop { writeOutput("."); } writeOutput("]"); } writeOutput("after=" & lgq.currentRow); }
assert("grouped loop leaves the query cursor on row 1", r, "[...][...][.]after=1");

savecontent variable="r" { loop query=lgcase group="g" { writeOutput("G=" & g & ":"); loop { writeOutput(v & ","); } writeOutput(";"); } }
assert("group compares case-insensitively by default", r, "G=a:1,2,;G=b:3,;");

savecontent variable="r" { loop query=lgcase group="g" groupCaseSensitive="true" { writeOutput("G=" & g & ":"); loop { writeOutput(v & ","); } writeOutput(";"); } }
assert("groupCaseSensitive splits a and A", r, "G=a:1,;G=A:2,;G=b:3,;");

savecontent variable="r" { loop query=lgq group="DEPT" { writeOutput(dept & ":"); loop group="TEAM" { writeOutput(team); } writeOutput(";"); } }
assert("group column name is case-insensitive", r, "A:xy;B:xy;A:x;");

savecontent variable="r" { loop query=lgempty group="dept" { writeOutput("X"); loop { writeOutput("Y"); } } }
assert("an empty query runs no group", r, "");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("pre;" & dept & ":" & name & ";post;"); } }
assert("no detail block: the body runs once per group, on its first row, statements around it as written", r, "pre;A:n1;post;pre;B:n4;post;pre;A:n7;post;");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("D=" & dept & ":"); loop { writeOutput(name & ","); } loop { writeOutput("z" & name & ","); } writeOutput(";"); } }
assert("two bare loops in the body both walk the group", r, "D=A:n1,n2,n3,zn1,zn2,zn3,;D=B:n4,n5,n6,zn4,zn5,zn6,;D=A:n7,zn7,;");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("D=" & dept & ":"); loop from=1 to=2 index="gi" { writeOutput(gi & ","); } writeOutput(";"); } }
assert("a loop with other attributes inside the group is an ordinary loop", r, "D=A:1,2,;D=B:1,2,;D=A:1,2,;");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("D=" & dept & ":"); if (true) { loop { writeOutput(name & ","); } } writeOutput(";"); } }
assert("the detail loop may stand inside an if", r, "D=A:n1,n2,n3,;D=B:n4,n5,n6,;D=A:n7,;");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("D=" & dept & ":"); try { loop { writeOutput(name & ","); } } catch (any e) {} writeOutput(";"); } }
assert("the detail loop may stand inside a try", r, "D=A:n1,n2,n3,;D=B:n4,n5,n6,;D=A:n7,;");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("D=" & dept & ":"); for (lgi = 1; lgi <= 2; lgi++) { loop { writeOutput(name); } writeOutput("|"); } writeOutput(";"); } }
assert("the detail loop may stand inside another loop (which repeats the walk)", r, "D=A:n1n2n3|n1n2n3|;D=B:n4n5n6|n4n5n6|;D=A:n7|n7|;");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("D=" & dept & ":"); loop { if (name == "n2") continue; writeOutput(name & ","); } writeOutput(";"); } }
assert("continue in the detail loop skips that row only", r, "D=A:n1,n3,;D=B:n4,n5,n6,;D=A:n7,;");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("D=" & dept & ":"); loop { if (name == "n2") break; writeOutput(name & ","); } writeOutput(";"); } }
assert("break in the detail loop ends that group's walk, the next group still runs", r, "D=A:n1,;D=B:n4,n5,n6,;D=A:n7,;");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("D=" & dept & ":"); loop { writeOutput(name); } break; } }
assert("break in the group body ends the whole loop", r, "D=A:n1n2n3");

savecontent variable="r" { lgn = 0; loop query=lgq group="dept" { loop { lgn++; } } writeOutput(lgn); }
assert("a counter in the detail body counts every row", r, "7");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("D=" & dept & ":"); loop query=lgq group="team" { writeOutput(team & "/" & name & ";"); } writeOutput("|"); } }
assert("an inner loop over a query of its own groups that query from the top", r, "D=A:x/n1;y/n3;x/n4;y/n5;x/n7;|D=B:x/n1;y/n3;x/n4;y/n5;x/n7;|D=A:x/n1;y/n3;x/n4;y/n5;x/n7;|");

savecontent variable="r" { loop query=lgq group="dept" { loop { writeOutput(name); } } writeOutput("/"); loop query=lgq group="team" { loop { writeOutput(name); } writeOutput(";"); } }
assert("sibling grouped loops", r, "n1n2n3n4n5n6n7/n1n2;n3;n4;n5n6;n7;");

savecontent variable="r" { cfloop(query=lgq, group="dept") { writeOutput("D=" & dept & ":"); cfloop() { writeOutput(name); } writeOutput(";"); } }
assert("cfloop(...) paren form groups too", r, "D=A:n1n2n3;D=B:n4n5n6;D=A:n7;");

savecontent variable="r" { cfloop(query=lgq, group="dept") { writeOutput("D=" & dept & ":"); cfloop(group="team") { writeOutput("T=" & team & "("); cfloop() { writeOutput(name & ","); } writeOutput(")"); } writeOutput(";"); } }
assert("paren form, two levels", r, "D=A:T=x(n1,n2,)T=y(n3,);D=B:T=x(n4,)T=y(n5,n6,);D=A:T=x(n7,);");

savecontent variable="r" { loop query=lgq group="dept" { writeOutput("D=" & dept & ":"); cfloop(group="team") { writeOutput("T=" & team & "("); loop { writeOutput(name & ","); } writeOutput(")"); } writeOutput(";"); } }
assert("script loop group, paren inner group, bare script detail", r, "D=A:T=x(n1,n2,)T=y(n3,);D=B:T=x(n4,)T=y(n5,n6,);D=A:T=x(n7,);");

savecontent variable="r" { loop query=lgq group="dept" startrow=3 { loop { writeOutput(name & ","); } writeOutput(";"); } }
assert("startrow groups only the rows from there on", r, "n3,;n4,n5,n6,;n7,;");

savecontent variable="r" { loop query=lgq group="dept" startrow=2 endrow=6 { writeOutput("D=" & dept & ":"); loop { writeOutput(name & ","); } writeOutput(";"); } }
assert("startrow + endrow where endrow closes a group", r, "D=A:n2,n3,;D=B:n4,n5,n6,;");

savecontent variable="r" { loop query=lgq group="dept" endrow=2 { loop { writeOutput(name & ","); } writeOutput(";"); } }
assert("endrow inside a group: the group is finished (Lucee)", r, "n1,n2,n3,;");

savecontent variable="r" { loop query=lgq group="dept" endrow=3 { loop { writeOutput(name & ","); } writeOutput(";"); } }
assert("endrow on a group's last row", r, "n1,n2,n3,;");

savecontent variable="r" { loop query=lgq group="dept" endrow=4 { loop { writeOutput(name & ","); } writeOutput(";"); } }
assert("endrow on a group's first row: that group is visited whole", r, "n1,n2,n3,;n4,n5,n6,;");

savecontent variable="r" { loop query=lgq group="dept" endrow=99 { loop { writeOutput(name & ","); } writeOutput(";"); } }
assert("endrow past the end is the end", r, "n1,n2,n3,;n4,n5,n6,;n7,;");

savecontent variable="r" { loop query=lgq group="dept" endrow=5 { writeOutput("D=" & dept & ":"); loop group="team" { writeOutput("T=" & team & "("); loop { writeOutput(name & ","); } writeOutput(")"); } writeOutput(";"); } }
assert("endrow inside the second group, two levels: the whole dept group", r, "D=A:T=x(n1,n2,)T=y(n3,);D=B:T=x(n4,)T=y(n5,n6,);");

savecontent variable="r" { loop query=lgq group="dept" startrow=2 endrow=2 { loop { writeOutput(name & ","); } writeOutput(";"); } }
assert("startrow=endrow=2: the group row 2 is in, from row 2", r, "n2,n3,;");

savecontent variable="r" { loop query=lgq group="dept" maxrows=2 { loop { writeOutput(name & ","); } writeOutput(";"); } }
assert("maxrows finishes the group it ends in", r, "n1,n2,n3,;");

savecontent variable="r" { loop query=lgq group="dept" startrow=2 maxrows=2 { loop { writeOutput(name & ","); } writeOutput(";"); } }
assert("startrow + maxrows", r, "n2,n3,;");

savecontent variable="r" { loop query=lgq group="dept" startrow=99 { writeOutput("x"); } }
assert("startrow past the end runs nothing", r, "");

savecontent variable="r" { loop query=lgq startrow=2 endrow=4 { writeOutput(name & ","); } }
assert("an ungrouped script query loop honours startrow + endrow", r, "n2,n3,n4,");

savecontent variable="r" { loop query=lgq startrow=2 maxrows=2 { writeOutput(name & ","); } }
assert("an ungrouped script query loop honours startrow + maxrows", r, "n2,n3,");

savecontent variable="r" { loop query=lgq startrow=3 endrow=1 { writeOutput(name); } }
assert("an ungrouped script query loop with startrow after endrow runs nothing", r, "");

savecontent variable="r" { loop group="dept" { writeOutput("once;"); } }
assert("a loop with a group and no query runs its body once", r, "once;");

savecontent variable="r" { lgb = 0; loop { lgb++; } writeOutput(lgb); }
assert("a bare loop outside any group runs its body once", r, "1");

savecontent variable="r" { lgb = 0; loop { lgb++; break; lgb++; } writeOutput(lgb); }
assert("a bare loop outside any group, break leaves it", r, "1");

savecontent variable="r" { for (lgi = 1; lgi <= 3; lgi++) { loop { writeOutput(lgi); } } }
assert("a bare loop inside a for loop runs once per pass", r, "123");

// a column that is not there throws on both engines
lgthrew = false;
try { savecontent variable="r" { loop query=lgq group="nocol" { writeOutput("x"); } } } catch (any e) { lgthrew = true; }
assert("group on a missing column throws", lgthrew, true);
</cfscript>

<!--- ============ a script loop inside a grouped tag: the <cfscript> holds the detail block ============ --->
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept">D=#dept#:<cfscript>loop { writeOutput(name & ","); }</cfscript>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("cfloop group: the detail block is a script loop", r, "D=A:n1,n2,n3,;D=B:n4,n5,n6,;D=A:n7,;")>
<cfsavecontent variable="r"><cfoutput><cfloop query="lgq" group="dept">D=#dept#:<cfscript>loop group="team" { writeOutput("T=" & team & "("); loop { writeOutput(name & ","); } writeOutput(")"); }</cfscript>;</cfloop></cfoutput></cfsavecontent>
<cfset assert("cfloop group: a script group loop and its script detail loop", r, "D=A:T=x(n1,n2,)T=y(n3,);D=B:T=x(n4,)T=y(n5,n6,);D=A:T=x(n7,);")>
<cfscript>
suiteEnd();
</cfscript>
