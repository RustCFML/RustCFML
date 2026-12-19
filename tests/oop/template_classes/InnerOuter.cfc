class {
	class Widget {
		static { static.WIDGET_TYPE = "gadget"; }
		function init( label ) { variables.label = label; return this; }
		function getLabel() { return variables.label; }
		function helperName() { return new Helper().name(); }
	}
	class Helper {
		function name() { return "helper"; }
	}
	class First {
		class Second {
			function deep() { return "second"; }
		}
		function makeSecond() { return new Second().deep(); }
		function outerSibling() { return new Helper().name(); }
	}
	class Animal {
		function speak() { return "says " & sound(); }
		function sound() { return "?"; }
	}
	class Dog extends="Animal" {
		function sound() { return "woof"; }
	}

	function getWidget( label ) { return new Widget( label ); }
	function dogSays() { return new Dog().speak(); }
	function deep() { return new First().makeSecond(); }
	function viaFirst() { return new First().outerSibling(); }
	function widgetType() { return Widget::WIDGET_TYPE; }
}
