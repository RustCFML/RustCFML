/**
 * A CFC that carries a closure and answers every java.util.function SAM method
 * by calling it — the same shape as ColdBox cbproxies' Function/Predicate/
 * Consumer/... CFCs, which cbstreams hands to createDynamicProxy().
 */
component {

	function init( required f ){
		variables.f = arguments.f;
		return this;
	}

	function apply( t, u ){
		return isNull( arguments.u ) ? variables.f( arguments.t ) : variables.f( arguments.t, arguments.u );
	}

	function test( t ){
		return variables.f( arguments.t );
	}

	function accept( t, u ){
		isNull( arguments.u ) ? variables.f( arguments.t ) : variables.f( arguments.t, arguments.u );
	}

	function applyAsInt( t ){
		return variables.f( arguments.t );
	}

	function applyAsLong( t ){
		return variables.f( arguments.t );
	}

	function applyAsDouble( t ){
		return variables.f( arguments.t );
	}

	function compare( a, b ){
		return variables.f( arguments.a, arguments.b );
	}

	function get(){
		return variables.f();
	}

	function run(){
		variables.f();
	}

	function call(){
		return variables.f();
	}

}
