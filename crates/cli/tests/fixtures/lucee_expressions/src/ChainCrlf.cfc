component {
	// The same chains with CRLF line ends: its spans are checked on them.
	variables.n = {b: {c: {d: function(x, y) { return x + y; }}}, x: {y: 5}, z: {w: 0}};
	function foo(x) { return {bar: x, baz: function() { return x; }}; }
	function k1(a) {
		return a
			? n.b
				.c
				.d(1,
					2)
			: n.x
				?.y;
	}
	function k2(a) {
		return a && n.b.
			c.
			d(1, 2) || n.z.
			w;
	}
	function k3(a) {
		return a || foo(
			1)
			.bar;
	}
	function k4(a) {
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
