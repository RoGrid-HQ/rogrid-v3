use std::path::PathBuf;

const COMMON_SOURCES: &[&str] = &[
    "Common/src/BytecodeWire.cpp",
    "Common/src/StringUtils.cpp",
    "Common/src/TimeTrace.cpp",
];

const AST_SOURCES: &[&str] = &[
    "Ast/src/Allocator.cpp",
    "Ast/src/Ast.cpp",
    "Ast/src/Confusables.cpp",
    "Ast/src/Cst.cpp",
    "Ast/src/Lexer.cpp",
    "Ast/src/Location.cpp",
    "Ast/src/Parser.cpp",
    "Ast/src/PrettyPrinter.cpp",
];

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let luau_root = manifest_dir.join("../../vendor/luau");

    let common_include = luau_root.join("Common/include");
    let ast_include = luau_root.join("Ast/include");

    let mut luau_build = cc::Build::new();
    luau_build
        .cpp(true)
        .warnings(false)
        .include(&common_include)
        .include(&ast_include);

    if cfg!(target_env = "msvc") {
        luau_build.flag("/std:c++17").flag("/EHsc");
    } else {
        luau_build.flag("-std=c++17");
    }

    for rel in COMMON_SOURCES.iter().chain(AST_SOURCES.iter()) {
        let path = luau_root.join(rel);
        println!("cargo:rerun-if-changed={}", path.display());
        luau_build.file(path);
    }

    luau_build.compile("luau_ast");

    let bridge_cpp = manifest_dir.join("cpp/bridge.cpp");
    let bridge_h = manifest_dir.join("cpp/bridge.h");
    let ast_json_cpp = manifest_dir.join("cpp/ast_json.cpp");
    let ast_json_h = manifest_dir.join("cpp/ast_json.h");
    println!("cargo:rerun-if-changed={}", bridge_cpp.display());
    println!("cargo:rerun-if-changed={}", bridge_h.display());
    println!("cargo:rerun-if-changed={}", ast_json_cpp.display());
    println!("cargo:rerun-if-changed={}", ast_json_h.display());

    let mut bridge_build = cc::Build::new();
    bridge_build
        .cpp(true)
        .include(manifest_dir.join("cpp"))
        .file(bridge_cpp)
        .file(ast_json_cpp);

    if cfg!(target_env = "msvc") {
        bridge_build
            .include(&common_include)
            .include(&ast_include)
            .flag("/std:c++17")
            .flag("/EHsc");
    } else {
        bridge_build
            .flag("-std=c++17")
            .flag("-isystem")
            .flag(&common_include)
            .flag("-isystem")
            .flag(&ast_include);
    }

    bridge_build.compile("rogrid_luau_bridge");
}
