component {

    function run(required string kind, required numeric n) {
        var out = "";
        switch (kind) {
            case "a":
                out = "A";
                break;
            case "b":
                out = "B";
                break;
            default:
                out = "other";
        }
        for (var i = 1; i <= n; i++) {
            out &= i;
        }
        while (n > 100) {
            n--;
        }
        try {
            if (n < 0) {
                throw(type = "neg");
            }
        } catch (any e) {
            out = "caught";
        }
        if (n > 1) {
            out &= "big";
        } else {
            out &= "small";
        }
        if (n == 99) {
            out &= "never";
        } else {
        }
        return out;
    }

}
