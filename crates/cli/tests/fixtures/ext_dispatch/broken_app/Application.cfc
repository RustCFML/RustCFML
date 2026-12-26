component {
	this.name = "ext-dispatch-broken";

	function onApplicationStart() {
		throw( message="the database is down" );
	}
}
