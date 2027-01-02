component {

	function a( required boolean flag ) {
		var r = 0;
		if ( arguments.flag ) { r = 1; } else { r = 2; }
		return r;
	}

	function b() { return 1; } function c() { return 2; }

}
