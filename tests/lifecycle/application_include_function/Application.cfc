component {
    this.name = "rustcfml-app-include-function-test";
    // The settings file declares a helper function; the handler files declare
    // the lifecycle handlers. Masa CMS builds its Application.cfc this way.
    include "settings.cfm";
    include "start_method.cfm";

    function onRequest(targetPage) {
        writeOutput("start=" & application.fromStart & ";request=" & aifHelper("req") & ";defined=" & isDefined("aifHelper"));
    }
}
