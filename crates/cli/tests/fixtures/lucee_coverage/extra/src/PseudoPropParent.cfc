component {
	// pins: the property lines of a parent are counted for every instance of the parent and of every child; an explicit getLabel() leaves them unchanged
	property name="label" default="p";
	property name="other" default="x";
	function getLabel() { return "parent"; }
}
