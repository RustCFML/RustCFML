component {
	function arr( x = [] ) {
		return x;
	}
	function st( x = {} ) {
		return x;
	}
	function ex( x = now() ) {
		return x;
	}
	function one( x = 1 ) {
		return x;
	}
	function ml(
		a = [
			1,
			2
		],
		b = {
			k: 1
		}
	) {
		return a;
	}
	function ordEmpty( x = [:] ) {
		return x;
	}
	function ordEq( x = [=] ) {
		return x;
	}
	function ordColon( x = [a:1] ) {
		return x;
	}
	function ordAssign( x = [a=1] ) {
		return x;
	}
}
