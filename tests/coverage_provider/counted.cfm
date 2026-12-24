<cfscript>
n = request.covN;
i = 0;
while ( i < n ) {
    i++;
}
j = 0;
do {
    j = j + 1;
} while ( j < n );
for ( k = 1; k <= n; k++ ) {
    j += k;
}
</cfscript>
