component {
	// Methods named like built-in array functions: a call that carries a
	// java.util collection must reach THESE, not the built-in of the same name.
	function isEmpty( x ) { return "user-isEmpty:" & x.size(); }
	function arrayLen( x ) { return "user-arrayLen:" & x.size(); }
	function len( x ) { return "user-len:" & x.size(); }
	function isArray( x ) { return "user-isArray"; }
}
