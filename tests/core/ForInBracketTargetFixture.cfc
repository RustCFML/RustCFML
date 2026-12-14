component {
	// for-in with an indexed loop variable inside a component method: the
	// target must be written on the instance's variables/this, and the
	// loop's hidden helper must not show up in the method's local scope.
	function init() {
		variables.slot = {};
		this.bag = {};
		return this;
	}
	function fillVariables() {
		for (variables.slot["cur"] in [1, 2, 3]) { }
		return variables.slot.cur;
	}
	function fillThis() {
		for (this.bag["cur"] in ["a", "b"]) { }
		return this.bag.cur;
	}
	function localKeys() {
		var holder = {};
		for (holder["v"] in [1, 2]) { }
		return structKeyList(local);
	}
	function localJson() {
		var holder = {};
		for (holder["v"] in [1, 2]) { }
		return findNoCase("forin", serializeJSON(local));
	}
}
