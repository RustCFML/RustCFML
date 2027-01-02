component {
	// pins: a dynamic default (an expression evaluated at each instantiation) is one statement like the static one, one hit per instance; url.x is set by the runner
	property name="fixed" default="1";
	property name="dyn" default="#url.x#";
}
