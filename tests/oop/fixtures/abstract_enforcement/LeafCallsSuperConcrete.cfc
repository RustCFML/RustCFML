component extends="GrandAbs" {
	function firstFn() { return "a"; }
	function secondFn() { return "b"; }
	function concrete() { return "leaf-" & super.concrete(); }
}
