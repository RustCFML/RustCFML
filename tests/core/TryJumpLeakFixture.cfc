component {
    // continue out of a try body, then a later throw must reach the OUTER catch only
    function run() {
        var log = [];
        try {
            for ( var i = 1; i <= 2; i++ ) {
                try { if ( i == 1 ) continue; arrayAppend( log, "b" & i ); }
                finally { arrayAppend( log, "fin" & i ); }
            }
            arrayAppend( log, "after" );
            throw "boom";
        } catch ( any e ) { arrayAppend( log, "outer" ); }
        return arrayToList( log, "," );
    }
}
