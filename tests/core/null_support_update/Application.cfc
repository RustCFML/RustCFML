/**
 * Fixture: an application WITHOUT null support (the default). The pages here
 * turn it on at runtime, with `application action="update"` and `<cfapplication>`.
 */
component {
    this.name = "rcfml_null_support_update_fixture";
    this.sessionManagement = false;
}
