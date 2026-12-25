/**
 * A functional-interface CFC whose apply() fails by calling a method it does not
 * have, and which also has get()/run(). The "has no function with name" error
 * comes from INSIDE apply(), so it must propagate rather than make the stream
 * shim fall back to get()/run().
 */
component {

	function apply( t ){
		return this.noSuchHelper( arguments.t );
	}

	function get(){
		return "wrong-fallback";
	}

	function run(){
		return "wrong-fallback";
	}

}
