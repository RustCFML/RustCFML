component {
	// Decisions whose operands are member chains broken over several lines (tabs): the span must run from the first token to the last,
	// whether the parser's end of a member access is short (Lucee 7.1: the end of the first name) or full (Lucee 8.0).
	variables.n = {b: {c: {d: function(x, y) { return x + y; }}}, x: {y: 5}, z: {w: 0}};
	function foo(x) { return {bar: x, baz: function() { return x; }}; }
	function c1(a) {
		return a
			? n.b
				.c
				.d(1,
					2)
			: n.x
				?.y;
	}
	function c2(a) {
		return a && n.b.
			c.
			d(1, 2) || n.z.
			w;
	}
	function c3(a) {
		return a || foo(
			1)
			.bar;
	}
	function c4(a) {
		var s = a ? n : {};
		return s?.x
			?.y ?: foo(
				2
			)
			.baz();
	}
	function c5(a) {
		return a ? foo(1)
			.baz()
			: n
			.b["c"]
			.d(
				1, 2);
	}
}
