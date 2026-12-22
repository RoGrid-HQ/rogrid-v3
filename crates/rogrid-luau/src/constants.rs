/// Official Luau parser fast flags enabled by default so RoGrid parses modern
/// Roblox Studio Luau syntax (including Luau Modularity `export` values and
/// conditional `if local` / `while local` bindings).
pub const DEFAULT_PARSER_BOOL_FLAGS: &[(&str, bool)] = &[
    ("LuauSolverV2", true),
    ("LuauExportValueSyntax", true),
    ("LuauExperimentalIfLocalSyntax", true),
    ("LuauExperimentalWhileLocalSyntax", true),
    ("LuauNoInline", true),
];
