component extends="Base" { variables.FLAGS = [ "a", "b" ]; private array function flags() { return variables.FLAGS; } public array function viaPriv() { return flags(); } }
