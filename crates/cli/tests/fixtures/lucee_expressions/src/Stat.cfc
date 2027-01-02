component {
	// A component with static members, the target of the :: accesses of StaticAccess.cfc.
	static {
		static.v = 5;
		static.s = {c: 7};
		static.z = 0;
	}
	static function f() { return 3; }
}
