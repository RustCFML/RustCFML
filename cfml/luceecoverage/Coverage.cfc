/**
 * The branch-coverage analysis of the lucee-coverage provider contract (v1), as
 * RustCFML answers it. RustCFML embeds this component and maps it at
 * /luceecoverage, so TestBox's CoverageGeneratorLuceeCoverage finds it with
 * createObject( "component", "luceecoverage.Coverage" ) and no mapping of yours.
 * (Do not map /luceecoverage to lucee-coverage's own CFML folder on RustCFML:
 * that one needs Lucee.)
 *
 * The recording is the engine's: start() and stop() on
 * createObject( "java", "io.github.xdecock.luceecoverage.Coverage" ). Everything
 * here asks that same object, which holds the counts. See docs/coverage.md.
 */
component {

	/**
	 * @root     parent of the captured folder (kept: paths are absolute here)
	 * @mapping  virtual path of the captured folder (kept, not needed)
	 * @source   name of the captured folder (kept, not needed)
	 * @include  not used: filtering is the caller's
	 * @exclude  not used
	 * @level    not used: statements are the only level
	 * @analysis not used: there is one implementation
	 */
	function init( string root = "", string mapping = "", string source = "", any include = "", any exclude = "", string level = "", string analysis = "" ){
		variables.root     = arguments.root;
		variables.mapping  = arguments.mapping;
		variables.source   = arguments.source;
		variables.recorder = createObject( "java", "io.github.xdecock.luceecoverage.Coverage" );
		variables.requestId = ""; // set on the instance forRequest() gives: its figures are the ones of that request
		return this;
	}

	/** What this analysis can and cannot do. */
	struct function capabilities(){
		return variables.recorder.capabilities();
	}

	/**
	 * line number (as a string) -> hits, for the executable lines of the file.
	 * Throws lucee.coverage.page when the file cannot be loaded.
	 */
	struct function lines( required string path, string requestId = "" ){
		if ( len( arguments.requestId ) ) { return forRequest( arguments.requestId ).lines( arguments.path ); }
		return variables.recorder.lines( arguments.path, variables.requestId );
	}

	/** The decisions of the file: [ { kind, line, reached, arms: [ { label, hits, measurable } ], spans } ]. */
	array function branches( required string path, string requestId = "" ){
		if ( len( arguments.requestId ) ) { return forRequest( arguments.requestId ).branches( arguments.path ); }
		return variables.recorder.branches( arguments.path, variables.requestId );
	}

	/** [ { line, reason } ] of what the analysis could not measure. */
	array function getBranchesNotMeasured( required string path, string requestId = "" ){
		if ( len( arguments.requestId ) ) { return forRequest( arguments.requestId ).getBranchesNotMeasured( arguments.path ); }
		return variables.recorder.getBranchesNotMeasured( arguments.path, variables.requestId );
	}

	/** [ { line, reason, statements, notRun } ]: the lines where two or more statements start and some ran and some never did. */
	array function partialLines( required string path, string requestId = "" ){
		if ( len( arguments.requestId ) ) { return forRequest( arguments.requestId ).partialLines( arguments.path ); }
		return variables.recorder.partialLines( arguments.path, variables.requestId );
	}

	/**
	 * The hits of each counted statement of the file, by START offset.
	 * { offsets: { "<offset>": hits }, crc32: "<8 hex, CRC-32 of the raw bytes>", instrumented: boolean }.
	 * Offsets are 0-based, in code points (a BOM is not counted). A file with nothing to log is
	 * instrumented = false, not an error. A file that changed since it was measured is answered from
	 * its current source (compare crc32). Throws lucee.coverage.page when the file cannot be loaded.
	 */
	struct function fileHits( required string path ){
		return variables.recorder.fileHits( arguments.path );
	}

	/**
	 * Forget the recording of a file (a path or an array of paths) and make the next load read it from
	 * disk. Returns how many files had anything to drop.
	 */
	numeric function recompile( required any path ){
		return variables.recorder.recompile( arguments.path );
	}

	/** Paths the recorder compiled that have nothing to log (instrumented = false). */
	array function unmeasuredFiles(){
		return variables.recorder.unmeasuredFiles();
	}

	// ---- per-request coverage: what did THIS request run? ----

	/**
	 * Open the request `id` on the calling thread: what it runs from now on (and what the cfthreads it
	 * starts while it is open run) is counted for it. It ends with endRequest(), or with the request.
	 */
	void function beginRequest( required string id ){
		variables.recorder.beginRequest( arguments.id );
	}

	/**
	 * Close the request: its counts are added to the global ones and its report is kept (until
	 * releaseRequest(), the cap of 256 reports or 600 s). Returns a Coverage for that request alone.
	 * An unknown id answers as a request that ran nothing, never an error.
	 */
	any function endRequest( required string id ){
		variables.recorder.endRequest( arguments.id );
		return forRequest( arguments.id );
	}

	/** Free the report of a finished request. Idempotent; an unknown id is a no-op. */
	void function releaseRequest( required string id ){
		variables.recorder.releaseRequest( arguments.id );
	}

	/**
	 * A Coverage whose lines(), branches(), partialLines() and getBranchesNotMeasured() answer for the
	 * request `id` (readable while it runs, and after it ends until released).
	 */
	any function forRequest( required string id ){
		var scoped = createObject( "component", "luceecoverage.Coverage" ).init( root = variables.root, mapping = variables.mapping, source = variables.source );
		scoped.scopeTo( arguments.id );
		return scoped;
	}

	/** For forRequest(): binds this instance to a request. */
	void function scopeTo( required string id ){
		variables.requestId = arguments.id;
	}

	/** The id of the request the calling thread records for; "" outside one. */
	string function currentRequest(){
		return variables.recorder.currentRequest();
	}

	/** The ids of the reports held (running and finished), sorted. */
	array function requestIds(){
		return variables.recorder.requestIds();
	}

	/** Whether the request `id` is known and has not ended. */
	boolean function requestRunning( required string id ){
		return variables.recorder.requestRunning( arguments.id );
	}

	/** Every request of the server (or the CLI) becomes a request of its own, `auto-<n>`. */
	void function perRequestAuto( required boolean on ){
		variables.recorder.perRequestAuto( arguments.on );
	}

	/** How many requests and tasks of requests have not ended: 0 means every figure is final. */
	numeric function requestsRunning(){
		return variables.recorder.requestsRunning();
	}

	/** A global read also adds what the running requests have counted so far (off by default). */
	void function liveGlobalRead( required boolean on ){
		variables.recorder.liveGlobalRead( arguments.on );
	}

	/** The request this instance answers for ("" on the Coverage itself). */
	string function getRequestId(){
		return variables.requestId;
	}

}
