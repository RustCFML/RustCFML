component {

	// the script forms of tags that Lucee 5 logs at another offset than Lucee 7 does: the hits of the arms must still be the ones of the code
	function run( required numeric n ) {
		var total = 0;
		loop from="1" to="#arguments.n#" index="i" {
			if ( i == 2 ) {
				continue;
			}
			total += i;
		}
		lock name="lucee-coverage-engine" type="exclusive" timeout="5" {
			if ( arguments.n > 1 ) {
				total += 10;
			} else {
				total += 20;
			}
		}
		transaction {
			if ( arguments.n > 2 ) {
				total += 100;
			}
		}
		thread name="lucee-coverage-engine-#createUUID()#" action="run" {
			if ( arguments.n > 5 ) {
				total += 1000;
			}
		}
		thread action="join";
		return total;
	}

}
