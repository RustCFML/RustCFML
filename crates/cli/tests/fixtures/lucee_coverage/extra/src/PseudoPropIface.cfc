interface {
	// pins: an interface has no pseudo-constructor: nothing is counted (fileHits instrumented=false). It cannot hold a property on Lucee 7.1: `property` does not
	// compile in a script interface and a tag interface "can only contain function definitions", so only its accessor is declared
	function getLabel();
}
