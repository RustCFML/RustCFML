component {
    // The statements outside the functions of a component (the pseudo-constructor) are never logged by Lucee: its if / for / switch / try
    // have no figure: they are not in branches() and are listed by getBranchesNotMeasured() (reason pseudo-constructor). A ternary and && there are measured
    // from the jumps. The same constructs in a function (inside()) are measured.
    variables.a = 1;
    if (variables.a == 1) {
        variables.b = 1;
    } else if (variables.a == 2) {
        variables.b = 2;
    } else {
        variables.b = 3;
    }
    for (i = 1; i <= 2; i++) {
        variables.c = i;
    }
    switch (variables.a) {
        case 1:
            variables.d = 1;
            break;
        default:
            variables.d = 2;
    }
    try {
        variables.e = 1;
    } catch (any e) {
        variables.e = 2;
    }
    variables.f = variables.a == 1 ? "x" : "y";
    variables.g = variables.a == 1 && variables.b == 1;

    function inside(required numeric n) {
        if (n == 1) {
            variables.b = 1;
        } else if (n == 2) {
            variables.b = 2;
        }
        for (var i = 1; i <= 2; i++) {
            variables.c = i;
        }
        switch (n) {
            case 1:
                variables.d = 1;
                break;
            default:
                variables.d = 2;
        }
        try {
            variables.e = 1;
        } catch (any e) {
            variables.e = 2;
        }
        return n == 1 ? "x" : "y";
    }
}
