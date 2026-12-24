component {
	// Decisions whose operands are :: accesses (static members), the way TestBox writes one: the span must cover the whole access,
	// the class and the name after the ::, on Lucee 7.1 as on 8.0. The class before the :: is a name (fixture.Stat::v); a variable
	// there (m.k::v, arguments.k::v) compiles but is looked up as a class name and throws when it runs, so those functions catch it.
	function s1(a) {
		var m = {k: 1};
		var blueprint = 0;
		try { blueprint = m.k::v ?: null; } catch (any e) { }
		return a;
	}
	function s2(a) {
		var blueprint = 0;
		try { blueprint = arguments.k::v ?: null; } catch (any e) { }
		return a;
	}
	function s3(a) {
		return a ? fixture.Stat::v : 0;
	}
	function s4(a) {
		return a && fixture.Stat::z;
	}
	function s5(a) {
		return fixture.Stat::z || a;
	}
	function s6(a) {
		return a ?: fixture.Stat::v;
	}
	function s7(a) {
		return fixture.Stat::s.c ?: a;
	}
	function s8(a) {
		return fixture.Stat::f() ?: a;
	}
	function s9(a) {
		return a ? 1
			: fixture.Stat::
			v;
	}
	function s10(a) {
		return Stat::v ?: a;
	}
	function s11(a) {
		return fixture.Stat::s.c && a;
	}
	function s12(a) {
		try { return a ? 1 : arguments.k::s.c; } catch (any e) { return 0; }
	}
	function s13(a) {
		try { return arguments.k::f() ?: a; } catch (any e) { return 0; }
	}
	function s14(a) {
		return java.lang.Integer::MAX_VALUE ?: null;
	}
	function s15(a) {
		return a ?: null;
	}
}
