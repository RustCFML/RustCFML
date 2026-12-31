<cfscript>
// `name: for/while/do` with `break name` / `continue name`, as on Lucee.
suiteBegin( "labelled loops" );

o = "";
outer: for ( i = 1; i <= 3; i++ ) { for ( j = 1; j <= 3; j++ ) { if ( j == 2 ) continue outer; o &= i & j & " "; } }
assert( "continue the outer for", trim( o ), "11 21 31" );
o = "";
top: for ( i = 1; i <= 3; i++ ) { for ( j = 1; j <= 3; j++ ) { if ( j == 2 ) break top; o &= i & j & " "; } }
assert( "break the outer for", trim( o ), "11" );
o = "";
w: while ( true ) { while ( true ) { break w; } o &= "stuck"; }
assert( "break the outer while", o, "" );
n = 0;
d: do { n++; for ( x in [ 1, 2 ] ) { if ( n < 3 ) continue d; break d; } } while ( n < 10 );
assert( "continue and break a do loop", n, 3 );
o = "";
keys: for ( k in { a: 1, b: 2 } ) { for ( x in [ 1, 2 ] ) { continue keys; } o &= "no"; }
assert( "continue a for-in", o, "" );
i = 0;
Lp: while ( i < 3 ) { i++; if ( i == 2 ) break lp; }
assert( "a label is not case-sensitive", i, 2 );

function inSwitch() {
	lbl: for ( var i = 1; i <= 5; i++ ) {
		switch ( i ) { case 1: continue lbl; default: break lbl; }
	}
	return i;
}
assert( "from inside a switch, in a function", inSwitch(), 2 );

function throughFinally() {
	var seen = "";
	out: for ( var i = 1; i <= 3; i++ ) {
		for ( var j = 1; j <= 3; j++ ) {
			try { if ( j == 2 ) continue out; seen &= j; } finally { seen &= "f"; }
		}
	}
	return seen;
}
assert( "a labelled jump runs the finally blocks it leaves", throughFinally(), "1ff1ff1ff" );

function plain() {
	var o = "";
	lp: for ( var i = 1; i <= 3; i++ ) {
		if ( i == 2 ) {
			continue
			o = "not a label";
		}
		o &= i;
	}
	return o;
}
assert( "a statement on the next line is not the label", plain(), "13" );

suiteEnd();
</cfscript>
