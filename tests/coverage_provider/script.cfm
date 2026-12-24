<cfscript>
n = request.covN;
r = "";
if ( n < 0 ) {
    r = "neg";
} else if ( n == 0 ) {
    r = "zero";
} else {
    r = "pos";
}
switch ( n ) {
    case 1:
        r &= "one";
        break;
    case 2:
        r &= "two";
        break;
    default:
        r &= "many";
}
for ( i = 1; i <= n; i++ ) {
    r &= i;
}
try {
    if ( n == 99 ) {
        throw "boom";
    }
} catch ( any e ) {
    r &= "caught";
}
request.covR = r;
</cfscript>
