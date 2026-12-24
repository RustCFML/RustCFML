component {
	// Operands with comments around them: a line comment after an operand, a block comment on the same line or between operands, a comment line
	// between operands, a comment between the dot and the name. The span of an operand runs from its first token to its last: never over a
	// comment that follows it (Lucee 8.0 ends a node after the comment of its line), and a comment inside one is part of it.
	variables.n = {b: {c: {d: function(x, y) { return x + y; }}}, x: {y: 5}, z: {w: 0}};
	function foo(x, y) { return true; }
	function k1(a) {
		return a && // first
			true && // second
			foo(a) // third
		;
	}
	function k2(a) {
		if (
			!a && // Not skipping
			foo( a & "/" & a ) && // Is it focused
			foo( a ) && // In label or no labels
			foo( a, a ) // In test results
		) {
			return 1;
		}
		return 2;
	}
	function k3(a) {
		return a || /* block */ false || /* between */ foo(a) /* after */ || n.x.y /* last */;
	}
	function k4(a) {
		return a // the test
			? foo(a) // the consequent
			: n.x.y; // the alternate
	}
	function k5(a) {
		return a ?: // the elvis
			foo(a); // after
	}
	function k6(a) {
		return a ?: foo(a) // trailing
			;
	}
	function k7(a) {
		return a
			// a comment line between the operands
			&& foo(a)
			// and another
			|| n.b.c.d(1, 2) // last one
			;
	}
	function k8(a) {
		return a && n.b. /* after the dot */ c.d(1, 2) || n.z. // line comment after the dot
			w;
	}
	function k9(a) {
		return a && ( // in the group
			foo(a) /* in */ ) && (foo(a) // end of the group
		);
	}
	function k10(a) {
		return a && foo( // inside the call
			a /* x */ ) // after the call
			|| false; // end
	}
	function k11(a) {
		return a && len("a // not a comment") && len('it''s /* not */ either') // but this is
			&& foo("#a# // x");
	}
	function k12(a) {
		return a && /* it's a quote ( in a comment */ foo(a) // and " here (
			|| n.x.y;
	}
	// the shape of BaseSpec.cfc of TestBox: a member call is the last operand, a line comment follows it, the condition closes on the next line
	function k13(a, spec = {skip: false, name: "s"}, runner = {canRunLabel: function(x, y) { return true; }, canRunSpec: function(x, y) { return true; }}, testResults = {}) {
		var suite = {slug: "x", name: "y"};
		// Verify we can execute
		if (
			!arguments.spec.skip && // Not skipping
			foo( suite.slug & "/" & arguments.spec.name ) && // Is the spec focused
			arguments.runner.canRunLabel( suite, arguments.testResults ) && // In label or no labels
			arguments.runner.canRunSpec( arguments.spec, arguments.testResults ) // In test results
		) {
			return 1;
		}
		return 2;
	}
}
