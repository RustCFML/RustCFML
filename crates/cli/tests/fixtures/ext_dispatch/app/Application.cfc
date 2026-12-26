component {
	this.name = "ext-dispatch-fixture";

	// Applications read these without asking whether there is a request, and
	// a dispatch may be what starts them.
	this.sessionManagement = Len( cgi.http_host ) && StructKeyExists( url, "x" ) && StructKeyExists( form, "x" );
	this.fromCookie        = cookie.x ?: "";

	function onApplicationStart() {
		server.extDispatchBoots = ( server.extDispatchBoots ?: 0 ) + 1;
		application.hits = 0;
		application.host = cgi.http_host & ( url.x ?: "" ) & ( form.x ?: "" ) & ( cookie.x ?: "" );
	}
}
