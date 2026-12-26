<cfscript>
suiteBegin("java.util collections: element equality and hashing follow the JVM (PR 597)");

HS = "java.util.HashSet"; AL = "java.util.ArrayList"; TS = "java.util.TreeSet";
function newSet() { return createObject( "java", HS ).init(); }
function newList() { return createObject( "java", AL ).init(); }

// ---- a query column reaches Java as its current-row value --------------------
q = queryNew( "name", "varchar", [ [ "a" ], [ "b" ] ] );
s = newSet(); s.add( q.name ); s.add( q.name[ 1 ] );
assert( "a query column and its row value are one element", s.size(), 1 );
s = newSet(); s.add( q.name ); s.add( q.name );
assert( "the same query column twice is one element", s.size(), 1 );

// ---- dates: java.util.Date.equals compares the millisecond --------------------
s = newSet(); s.add( createDate( 2020, 1, 1 ) ); s.add( createDate( 2020, 1, 1 ) );
assert( "two equal dates are one element", s.size(), 1 );
s = newSet(); s.add( createDateTime( 2020, 1, 1, 1, 2, 3 ) ); s.add( createDateTime( 2020, 1, 1, 1, 2, 3 ) );
assert( "two equal date-times are one element", s.size(), 1 );
s = newSet(); s.add( createDateTime( 2020, 1, 1, 1, 2, 3 ) ); s.add( createDateTime( 2020, 1, 1, 1, 2, 4 ) );
assert( "date-times a second apart are two elements", s.size(), 2 );
l = newList(); l.add( createDate( 2020, 1, 1 ) );
assert( "indexOf finds an equal date", l.indexOf( createDate( 2020, 1, 1 ) ), 0 );
k = newList(); k.add( createDate( 2020, 1, 1 ) );
l.retainAll( k );
assert( "retainAll keeps equal dates", l.size(), 1 );
dts = createObject( "java", TS ).init(); dts.add( createDate( 2020, 1, 1 ) ); dts.add( createDate( 2021, 1, 1 ) );
assert( "a TreeSet orders dates", dts.size(), 2 );
assert( "and the first is the earlier", dateFormat( dts.first(), "yyyy" ), "2020" );

// ---- nested collections compare by content ---------------------------------
s = newSet();
a = newList(); a.add( 1 ); a.add( 2 );
b = newList(); b.add( 1 ); b.add( 2 );
s.add( a ); s.add( b );
assert( "equal nested lists are one element", s.size(), 1 );
outer = newList(); outer.add( a );
assert( "indexOf finds an equal nested list", outer.indexOf( b ), 0 );
c = newList(); c.add( 2 ); c.add( 1 );
assert( "list order matters", outer.indexOf( c ), -1 );

// ---- components and functions are identity objects ----------------------------
cfc = new java_shims.JavaEqThing();
s = newSet(); s.add( cfc ); s.add( cfc );
assert( "the same component twice is one element", s.size(), 1 );
s = newSet(); s.add( new java_shims.JavaEqThing() ); s.add( new java_shims.JavaEqThing() );
assert( "two component instances are two elements", s.size(), 2 );
l = newList(); l.add( cfc );
assert( "indexOf finds the component by identity", l.indexOf( cfc ), 0 );
f = function() {};
s = newSet(); s.add( f ); s.add( f );
assert( "the same closure twice is one element", s.size(), 1 );

// ---- TreeSet: only Comparable elements --------------------------------------
for ( bad in [ { a: 1 }, new java_shims.JavaEqThing() ] ) {
	t = createObject( "java", TS ).init();
	threw = "";
	thrownType = "";
	try { t.add( bad ); t.add( isStruct( bad ) ? { a: 2 } : new java_shims.JavaEqThing() ); } catch ( any e ) { threw = e.message; thrownType = e.type; }
	matched = findNoCase( "cannot be cast to class java.lang.Comparable", threw ) > 0;
	// A reused Lucee server loses the message: once the JIT has seen enough of
	// these throws, the JVM raises a preallocated exception without one
	// (OmitStackTraceInFastThrow). Its class is still the right one.
	if ( !isRustCFML() ) matched = matched || thrownType == "java.lang.ClassCastException";
	assertTrue( "TreeSet rejects a non-Comparable element (" & threw & ")", matched );
}

suiteEnd();
</cfscript>
