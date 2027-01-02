component {
	static {
		before1 = 1;
		before2 = 2;
		throw( type = "probe.boom", message = "static block failed" );
		after1 = 3;
	}
	function run() {
		return 1;
	}
}
