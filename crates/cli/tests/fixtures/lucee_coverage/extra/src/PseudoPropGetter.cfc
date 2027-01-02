component {
	// pins: calling the getter (explicit getLabel(), here) does not change the property counts: the runner calls it on every instance
	property name="label" default="p";
	function getLabel() { return "explicit"; }
}
