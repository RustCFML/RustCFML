component {
    // the body of an if on the line of its condition: the return is the innermost statement of that line, the jumps are the condition's
    function andReturn( a ) {
        if ( a && !a ) { return 1; }
        return 2;
    }

    function orReturn( a ) {
        if ( a || !a ) { return 1; }
        return 2;
    }

    function andAssign( a ) {
        var x = 0;
        if ( a && !a ) { x = 1; }
        return x;
    }
}
