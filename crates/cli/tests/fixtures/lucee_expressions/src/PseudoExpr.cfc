component {
	// decisions inside the expressions of statements outside the functions: counted once per instance
	variables.a = request.pcA;
	variables.b = variables.a > 0 ? "pos" : "neg";
	variables.c = variables.a > 0 && variables.b == "pos";
	if ( variables.a > 5 || variables.b == "pos" ) {
		variables.d = 1;
	}
	variables.e = request.pcMissing ?: "none";
}
