component {
	function e1(a) { return "😀😀" & (a ? "b" : "c"); }
	function e2(a, s) { return "😀" & (a && s.name); }
	function e3(a, s) { return a ?: "😀".len(); }
}
