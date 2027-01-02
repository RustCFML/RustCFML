component {

    function run(required numeric x) {
        var y = 0;
        if (x > 0) y = 1; else y = 2;
        if (x > 5) {
            do {
                y++;
            } while (y < 3);
        }
        switch (x) {
            case 1:
            case 2:
                y = 3;
                break;
            default:
                y = 4;
        }
        for (var k in [1, 2]) y += k;
        try {
            y = 1;
        } catch (any e) {
            y = 2;
        } finally {
            y = 3;
        }
        return y;
    }

}
