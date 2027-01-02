component {
	function c1(a, b) { return a ? "x" : "y"; }
	function c2(a, s) {
		return a
			? s.name
			: f(1,
				2);
	}
	function c3(a, b) { return a
		&& b; }
	function f(x, y) { return x; }
}
