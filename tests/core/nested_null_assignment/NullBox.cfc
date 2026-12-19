component {
    function nl() { return javaCast( "null", "" ); }

    function run() {
        // `this.` and `variables.` members of a component: a null written two
        // levels down lands in a STRUCT, so the key is kept.
        this.a = {};
        this.a.k = nl();
        variables.b = {};
        variables.b.x = {};
        variables.b.x.k = nl();
        return structCount( this.a ) & ":" & structCount( variables.b.x );
    }
}
