component {
    // The condition is tested after each run of the body: i < 3 && a is evaluated 3 times for a = true (i = 1, 2, 3), once for a = false.
    function d1(a) {
        var i = 0;
        do {
            i++;
        } while (i < 3 && a);
        return i;
    }
    function w1(a) {
        var i = 0;
        while (i < 3 && a) {
            i++;
        }
        return i;
    }
}
