<cfscript>
suiteBegin("Assignment as a value: compound operators and value positions");

// On Lucee an assignment is an expression wherever one may stand, and its
// value is the assigned value. RustCFML took `return x &= y` as `return x`
// followed by a stray statement, and rejected `( n += 4 )` at parse time.
function cavReturnConcat() { var s = "a"; return s &= ".docx"; }
function cavReturnAdd() { var n = 1; return n += 4; }
function cavReturnSub() { var n = 9; return n -= 4; }
function cavReturnMul() { var n = 3; return n *= 4; }
function cavReturnDiv() { var n = 12; return n /= 4; }
function cavReturnMod() { var n = 13; return n %= 5; }
function cavParen() { var n = 1; var m = ( n += 4 ); return m & "/" & n; }
function cavStructMember() { var s = { a = "x" }; var r = ( s.a &= "y" ); return r & "/" & s.a; }
function cavArrayElement() { var a = [ 1, 2 ]; var r = ( a[ 2 ] += 10 ); return r & "/" & a[ 2 ]; }
function cavArgument() { var n = 1; return len( n &= "23" ) & "/" & n; }
function cavTernary() { var n = 1; return true ? n += 2 : 0; }
function cavChain() { var a = 1; var b = 2; a += b += 3; return a & "/" & b; }
function cavCondition() { var n = 1; if ( ( n += 1 ) == 2 ) { return "yes" & n; } return "no"; }
function cavScoped() { variables.cavV = "p"; return variables.cavV &= "q"; }
function cavPlainTernary() { var n = 1; return true ? ( n = 3 ) : 0; }
function cavPlainChain() { var n = 1; var m = n = 7; return m & "/" & n; }
function cavStatement() { var n = 1; n += 4; var s = "a"; s &= "b"; return n & "/" & s; }
function cavLoop() { var t = 0; for ( var i = 0; i < 6; i += 2 ) { t += i; } return t; }

assert( "return s &= v", cavReturnConcat(), "a.docx" );
assert( "return n += v", cavReturnAdd(), 5 );
assert( "return n -= v", cavReturnSub(), 5 );
assert( "return n *= v", cavReturnMul(), 12 );
assert( "return n /= v", cavReturnDiv(), 3 );
assert( "return n %= v", cavReturnMod(), 3 );
assert( "m = ( n += v )", cavParen(), "5/5" );
assert( "( s.a &= v )", cavStructMember(), "xy/xy" );
assert( "( a[ 2 ] += v )", cavArrayElement(), "12/12" );
assert( "as a function argument", cavArgument(), "3/123" );
assert( "as a ternary arm", cavTernary(), 3 );
assert( "a += b += v", cavChain(), "6/5" );
assert( "in a condition", cavCondition(), "yes2" );
assert( "on a scoped variable", cavScoped(), "pq" );
assert( "plain assignment as a ternary arm", cavPlainTernary(), 3 );
assert( "var m = n = v", cavPlainChain(), "7/7" );
assert( "statement forms are unchanged", cavStatement(), "5/ab" );
assert( "for increment i += 2", cavLoop(), 6 );

suiteEnd();
</cfscript>
