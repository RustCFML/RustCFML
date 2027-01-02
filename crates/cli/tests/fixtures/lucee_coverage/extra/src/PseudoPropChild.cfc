component extends="PseudoPropParent" {
	// pins: a child that redeclares `label` (type, default, getter, setter) counts its own line and the parent's two: both declarations are statements
	property name="label" type="numeric" default="1" getter="false" setter="false";
	function getLabel() { return "child"; }
}
