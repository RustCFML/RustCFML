component implements="PseudoPropIface" {
	// loads the interface PseudoPropIface; its own property is counted once per instance
	property name="label";
	function getLabel() { return "impl"; }
}
