component {

    // The line of an else if is the line of its "if", whatever comes between it and its condition.
    function run(required numeric x) {
        var y = 0;
        if (x == 1) {
            y = 1;
        } else if (
            x == 2
        ) {
            y = 2;
        } else /* c */ if (x == 3) {
            y = 3;
        } else
        if (x == 4) {
            y = 4;
        } else // trailing
            if (x == 5) y = 5;
        else if ( // a comment before the condition
            !(x == 6)
        ) {
            y = 6;
        } else if (
            not isNull( url.nope ) // a comment after
        ) {
            y = 7;
        } else {
            y = 8;
        }
        return y;
    }

    function plain(required numeric x) {
        if (x == 1) {
            return 1;
        } else if (x == 2) {
            return 2;
        }
        return 0;
    }

}
