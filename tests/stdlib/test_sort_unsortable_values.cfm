<cfscript>
suiteBegin("stdlib: arraySort/listSort refuse values they cannot order, as Lucee does");

function sortThrows( arr, type ) {
	try { arraySort( arr, type ); return ""; } catch ( any e ) { return e.message; }
}
function listSortThrows( list, type ) {
	try { listSort( list, type ); return ""; } catch ( any e ) { return e.message; }
}
msg = "can only sort arrays with simple values";

// Numeric: numbers, numeric strings, booleans and dates are accepted.
a = [ "5", " 2 ", "1e1", "true", ".5", "+3", "08", "-0", 4 ];
arraySort( a, "numeric" );
assert("numeric accepts numeric strings and booleans", a.toList( "|" ), "-0|.5|true| 2 |+3|4|5|08|1e1");
assert("listSort numeric accepts the same", listSort( "5| 2 |1e1|yes|.5", "numeric", "asc", "|" ), ".5|yes| 2 |5|1e1");

// Anything else throws, and leaves the array as it was.
for ( v in [ "x", "NaN", "nan", "Infinity", "-Infinity", "0x10", "1d", "1,000", "", " ", "12abc" ] ) {
	assert("numeric refuses [#v#]", sortThrows( [ "5", v, "3" ], "numeric" ), msg);
}
assert("listSort numeric refuses NaN", listSortThrows( "5,NaN,3", "numeric" ), msg);
assert("listSort numeric refuses a padded word", listSortThrows( " 3 , x ,1", "numeric" ), msg);
keep = [ "5", "x", "3" ];
sortThrows( keep, "numeric" );
assert("a refused sort leaves the array unchanged", keep.toList(), "5,x,3");

// Many NaN elements used to break the comparator's order and crash the engine.
big = [];
for ( i = 1; i <= 40; i++ ) arrayAppend( big, i mod 3 == 0 ? "NaN" : toString( 41 - i ) );
assert("40 elements with NaN throw instead of crashing", sortThrows( big, "numeric" ), msg);
assert("listSort with many NaN throws", listSortThrows( arrayToList( big ), "numeric" ), msg);

// A single element is never compared, so it never throws.
one = [ "x" ];
arraySort( one, "numeric" );
assert("one non-numeric element is left alone", one.toList(), "x");
assert("listSort of one non-numeric item", listSort( "x", "numeric" ), "x");

// Complex values throw in every sort type; binary and dates sort as text.
assert("struct in a text sort", sortThrows( [ "b", {}, "a" ], "text" ), msg);
assert("array in a textnocase sort", sortThrows( [ "b", [ 1 ], "a" ], "textnocase" ), msg);
assert("function in a text sort", sortThrows( [ "b", function(){}, "a" ], "text" ), msg);
assert("query in a text sort", sortThrows( [ "b", queryNew( "x" ), "a" ], "text" ), msg);
assert("binary in a text sort is fine", sortThrows( [ "b", charsetDecode( "hi", "utf-8" ), "a" ], "text" ), "");
assert("date in a text sort is fine", sortThrows( [ "b", createDate( 2020, 1, 1 ), "a" ], "text" ), "");

// An unknown sort type throws, naming the type as passed.
assert("arraySort unknown type", sortThrows( [ "b", "a" ], "Bogus" ), "invalid sort type [Bogus], sort types are [text, textNoCase, numeric]");
assert("listSort unknown type", listSortThrows( "b,a", "bogus" ), "invalid sort type [bogus], sort types are [text, textNoCase, numeric]");
suiteEnd();
</cfscript>
