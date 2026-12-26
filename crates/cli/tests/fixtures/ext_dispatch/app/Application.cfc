component {
	this.name = "ext-dispatch-fixture";

	function onApplicationStart() {
		server.extDispatchBoots = ( server.extDispatchBoots ?: 0 ) + 1;
		application.hits = 0;
	}
}
