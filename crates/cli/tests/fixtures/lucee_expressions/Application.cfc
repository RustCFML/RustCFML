component {
    this.name = "expressions";
    this.nullSupport = true; // the fixtures use the null literal
    this.mappings["/fixture"] = getDirectoryFromPath(getCurrentTemplatePath()) & "src";
}
