abstract component {
	// pins: an abstract component is never instantiated itself, but its property line is counted for every instance of a child
	property name="label" default="abs";
	function f() { return 1; }
}
