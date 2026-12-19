/**
 * Fixture: an application with null support ON. test_nested_null_assignment.cfm
 * calls index.cfm over HTTP so the same cases run under `nullSupport = true`
 * as well as under the runner's default (false). The runner is one application,
 * so the other mode needs an application of its own.
 */
component {
    this.name = "rcfml_nested_null_assignment_fixture";
    this.sessionManagement = false;
    this.nullSupport = true;
}
