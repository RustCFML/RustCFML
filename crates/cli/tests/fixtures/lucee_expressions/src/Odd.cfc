component {
	// Shapes whose end the parser gets short: a member access, a call, a struct or an array literal; tabs and multi-byte text come before some spans.
	function o1(a, s) { return s.name && a.k.y; }
	function o2(a, s) { return s.items[1] ? a.f(1) : s.k; }
	function o3(a, s) { return !a || s.f(a); }
	function o4(a) { return "é€" & (a ? "ü" : "ñ"); }
	function o5(a, s) { return s?.x ?: a.y; }
	function o6(a, s) { return a ? s : {}; }
	function o7(a, s) { return a ? {k: [1, "x)"], n: s.name} : [a.f(1, "]")]; }
	function o8(a, s) { return a && s.f(s.g(1), "("); }
	function o9(a, s) {
		return a
			? s
				.name
				.first()
			: "z";
	}
	function o10(a, s) { return s.a.k ?: a.f(); }
	function o11(a, s) { return a ? "#s.f("y")#" : 'it''s'; }
	function o12(a, s) { return (a || s.k) && (s.name ? 1 : 2); }
	function o13(a, s) { return a ? "pre#s.k#post" : "#s.k#" & "x"; }
	function f(x = 0, y = 0) { return x; }
}
