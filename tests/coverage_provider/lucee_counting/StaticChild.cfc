component extends="StaticA" {
	static {
		CHILD = {
			c : 3
		};
		childCounter = 1;
	}
	function runChild() {
		return static.CHILD.c;
	}
}
