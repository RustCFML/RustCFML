abstract component {
	abstract function hook();
	function run() { return this.hook(); }
}
