<cfscript>
// A script assignment and `cfset` compile by different paths. These pin the
// cases where the two could drift apart; Lucee gives the same answer for both.
suiteBegin( "assignment: script and cfset agree on the edge cases" );
function nothing() {}
</cfscript>

<!--- a quoted target --->
<cfscript>
"variables.qa" = 1;
assert( "script: a quoted target", variables.qa, 1 );
</cfscript>
<cfset "variables.qa" = 1>
<cfset assert( "cfset: a quoted target", variables.qa, 1 )>

<!--- an interpolated target --->
<cfscript>
p = "qb";
"variables.#p#" = 2;
assert( "script: an interpolated target", variables.qb, 2 );
p = "qb";
</cfscript>
<cfset "variables.#p#" = 2>
<cfset assert( "cfset: an interpolated target", variables.qb, 2 )>

<!--- an interpolated simple name --->
<cfscript>
n = 3;
"qc#n#" = 4;
assert( "script: an interpolated simple name", variables.qc3, 4 );
n = 3;
</cfscript>
<cfset "qc#n#" = 4>
<cfset assert( "cfset: an interpolated simple name", variables.qc3, 4 )>

<!--- null removes a variable --->
<cfscript>
x = 1;
x = nothing();
assert( "script: null removes a variable", structKeyExists( variables, "x" ), false );
x = 1;
</cfscript>
<cfset x = nothing()>
<cfset assert( "cfset: null removes a variable", structKeyExists( variables, "x" ), false )>

<!--- null to a struct member --->
<cfscript>
s = { k: 1 };
s.k = nothing();
assert( "script: null to a struct member", structKeyExists( s, "k" ) & "/" & structCount( s ), "false/1" );
s = { k: 1 };
</cfscript>
<cfset s.k = nothing()>
<cfset assert( "cfset: null to a struct member", structKeyExists( s, "k" ) & "/" & structCount( s ), "false/1" )>

<!--- null to a bracket key --->
<cfscript>
s = { k: 1 };
s[ "k" ] = nothing();
assert( "script: null to a bracket key", structKeyExists( s, "k" ) & "/" & structCount( s ), "false/1" );
s = { k: 1 };
</cfscript>
<cfset s[ "k" ] = nothing()>
<cfset assert( "cfset: null to a bracket key", structKeyExists( s, "k" ) & "/" & structCount( s ), "false/1" )>

<!--- null removes variables.x --->
<cfscript>
variables.vx = 1;
variables.vx = nothing();
assert( "script: null removes variables.x", structKeyExists( variables, "vx" ), false );
variables.vx = 1;
</cfscript>
<cfset variables.vx = nothing()>
<cfset assert( "cfset: null removes variables.x", structKeyExists( variables, "vx" ), false )>

<!--- null removes request.x --->
<cfscript>
request.rx = 1;
request.rx = nothing();
assert( "script: null removes request.x", structKeyExists( request, "rx" ), false );
request.rx = 1;
</cfscript>
<cfset request.rx = nothing()>
<cfset assert( "cfset: null removes request.x", structKeyExists( request, "rx" ), false )>

<!--- null to a new key --->
<cfscript>
s = {};
s.n = nothing();
assert( "script: null to a new key", structCount( s ), 1 );
s = {};
</cfscript>
<cfset s.n = nothing()>
<cfset assert( "cfset: null to a new key", structCount( s ), 1 )>

<!--- a chain of two --->
<cfscript>
ca = cb = 5;
assert( "script: a chain of two", ca & "/" & cb, "5/5" );
</cfscript>
<cfset ca = cb = 5>
<cfset assert( "cfset: a chain of two", ca & "/" & cb, "5/5" )>

<!--- a chain into an element and a member --->
<cfscript>
a = [ 0 ];
s = {};
a[ 1 ] = s.k = 7;
assert( "script: a chain into an element and a member", a[ 1 ] & "/" & s.k, "7/7" );
a = [ 0 ];
s = {};
</cfscript>
<cfset a[ 1 ] = s.k = 7>
<cfset assert( "cfset: a chain into an element and a member", a[ 1 ] & "/" & s.k, "7/7" )>

<!--- a chain into variables and a bracket key --->
<cfscript>
s = {};
variables.cv = s[ "j" ] = 8;
assert( "script: a chain into variables and a bracket key", variables.cv & "/" & s.j, "8/8" );
s = {};
</cfscript>
<cfset variables.cv = s[ "j" ] = 8>
<cfset assert( "cfset: a chain into variables and a bracket key", variables.cv & "/" & s.j, "8/8" )>

<!--- a member path is created --->
<cfscript>
structDelete( variables, "nw" );
nw.a.b = 1;
assert( "script: a member path is created", nw.a.b, 1 );
structDelete( variables, "nw" );
</cfscript>
<cfset nw.a.b = 1>
<cfset assert( "cfset: a member path is created", nw.a.b, 1 )>

<!--- a path under an index is created --->
<cfscript>
arr = [];
arr[ 2 ].x = 1;
assert( "script: a path under an index is created", arrayLen( arr ) & "/" & arr[ 2 ].x, "2/1" );
arr = [];
</cfscript>
<cfset arr[ 2 ].x = 1>
<cfset assert( "cfset: a path under an index is created", arrayLen( arr ) & "/" & arr[ 2 ].x, "2/1" )>

<cfset suiteEnd()>
