component {
	static {
		COLORS = {
			a : 1,
			b : 2
		};
		counter = 0;
	}
	function run() {
		return static.COLORS.a;
	}
	static function sf() {
		return 1;
	}
}
