component {
    function nl() { return javaCast( "null", "" ); }
    function thisNull() { this.tn = nl(); return structKeyExists( this, "tn" ) & "|" & isNull( this.tn ); }
    function varsNull() { variables.vn = nl(); return isNull( variables.vn ) & "|" & isNull( vn ); }
    function localNull() { var ln = nl(); return isNull( ln ) & "|" & structKeyExists( local, "ln" ); }
    function reqA( required a ) { return isNull( a ); }
    function reqAB( required a, required b ) { return isNull( a ); }
}
