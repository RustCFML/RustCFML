<cfscript>
request.trace = [];
function t( s ) { request.trace.append( s ); }
// (a)
a = new StaticA(); a.run(); t( "a: new StaticA ok" );
// (b) child first (twice), then parent once; parent first once, then child twice
c1 = new StaticChild(); c2 = new StaticChild(); c1.runChild(); c2.runChild();
a2 = new StaticA();
t( "b1: new StaticChild x2 then new StaticA x1 ok" );
p = new StaticP(); p.run();
k1 = new StaticC(); k2 = new StaticC(); k1.runKid();
t( "b2: new StaticP x1 then new StaticC x2 ok" );
// (c1)
for ( i = 1; i <= 3; i++ ) {
	try { th = new StaticThrow(); th.run(); t( "c1 try " & i & ": new StaticThrow ok" ); }
	catch ( any e ) { t( "c1 try " & i & ": " & e.type & " | " & e.message ); }
}
// (c2) loaded only
try { md = getComponentMetaData( "StaticLoaded1" ); t( "c2 StaticLoaded1 getComponentMetaData ok name=" & md.name ); } catch ( any e ) { t( "c2 StaticLoaded1 meta ERR " & e.type & " | " & e.message ); }
try { o = createObject( "component", "StaticLoaded2" ); t( "c2 StaticLoaded2 createObject(component) without init ok" ); } catch ( any e ) { t( "c2 StaticLoaded2 createObject ERR " & e.type & " | " & e.message ); }
try { r = StaticLoaded3::sf(); t( "c2 StaticLoaded3::sf() returned " & r ); } catch ( any e ) { t( "c2 StaticLoaded3::sf ERR " & e.type & " | " & e.message ); }
// (c3): StaticPre was instantiated before begin(); use it again now
pr = new StaticPre(); pr.run(); StaticPre::sf(); t( "c3: new StaticPre after begin ok" );
</cfscript>
