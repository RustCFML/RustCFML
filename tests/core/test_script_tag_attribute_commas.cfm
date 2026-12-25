<cfscript>
suiteBegin("script tags: commas between attributes (GH ##613)");

savecontent variable="b613",trim=true { echo( "x" ); }
assert( "savecontent, commas", trim( b613 ), "x" );
savecontent variable="b613" , trim=true { echo( "y" ); }
assert( "savecontent, spaces around the comma", trim( b613 ), "y" );

r613 = "";
lock name="gh613",type="exclusive",timeout=5 { r613 &= "a"; }
lock name="gh613",type="exclusive" timeout=5 { r613 &= "b"; }
lock name="gh613" type="exclusive" timeout=5 { r613 &= "c"; }
lock name="gh613",timeout=5, { r613 &= "d"; }
lock
	name="gh613",
	type="exclusive",
	timeout=5
{
	r613 &= "e";
}
assert( "lock: commas, mixed, spaces, trailing comma, one per line", r613, "abcde" );

r613 = "";
loop from=1,to=3,index="i613" { r613 &= i613; }
loop from=1 to=2,index="i613" { r613 &= i613; }
loop list="p,q",index="i613" { r613 &= i613; }
loop array=[ 7, 8 ],item="v613",index="i613" { r613 &= i613 & v613; }
assert( "loop: the commas of a value stay in the value", r613, "12312pq1728" );

n613 = 3;
r613 = "";
loop from=n613 - 1,to=true ? 4 : 0,index="i613" { r613 &= i613; }
assert( "loop: expressions as attribute values", r613, "234" );

thread name="gh613t",action="run" { thread.x = 1; }
thread action="join",name="gh613t";
assert( "thread, with and without a body", cfthread.gh613t.x, 1 );

src613 = queryNew( "a", "varchar", [ [ "x" ], [ "y" ] ] );
query name="q613",dbtype="query" { echo( "select a from src613" ); }
assert( "query", q613.recordCount, 2 );

param name="p613",default="one";
assert( "param, no body", p613, "one" );

suiteEnd();
</cfscript>
