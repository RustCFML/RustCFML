component {

	function hit() {
		lock scope="application" type="exclusive" timeout="10" {
			application.hits = application.hits + 1;
			return application.hits;
		}
	}

	function boots() {
		return server.extDispatchBoots;
	}

	function echo( required string text ) {
		return arguments.text;
	}

	function fail() {
		throw( type="gateway.refused", message="no such mailbox", detail="check the address" );
	}

	function writeThenFail() {
		application.hits = 500;
		throw( message="failed after writing" );
	}

	function abortNow() {
		abort;
	}

	function slow( required numeric ms ) {
		sleep( arguments.ms );
		return "slept";
	}

	function deep( required numeric n ) {
		return arguments.n == 0 ? 0 : 1 + deep( arguments.n - 1 );
	}
}
