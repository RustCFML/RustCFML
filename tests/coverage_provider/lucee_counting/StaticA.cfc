component {
	static {
		CFG = {
			a : 1,
			b : 2
		};
		counter = 0;
		if ( CFG.a == 1 ) {
			mode = "one";
			flag = true;
		} else {
			mode = "other";
			flag = false;
		}
	}
	function run() {
		return static.CFG.a;
	}
}
