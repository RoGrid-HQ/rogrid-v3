use std::path::Path;

use crate::compiler::ir::{ModuleIr, Realm};
use crate::compiler::layout::{is_init_file, logical_key, path_segments, service_subpath};
use crate::compiler::luau;
use crate::constants;

/// Builds a valid Roblox Luau `require(...)` call expression from `importer` to `target`.
pub fn format_roblox_require(
    importer: &ModuleIr,
    target: &ModuleIr,
    is_multi_place: bool,
) -> String {
    let target_subpath = service_subpath(target, is_multi_place);

    if importer.realm == target.realm {
        let importer_subpath = service_subpath(importer, is_multi_place);
        let rel = compute_relative_luau_require(&importer_subpath, &target_subpath);
        return format!("require(\"{}\")", luau::escape_string(&rel));
    }

    // Cross-realm validated requires always target `Realm::Shared` (`ReplicatedStorage`).
    debug_assert_eq!(target.realm, Realm::Shared);
    let logical = logical_key(&target_subpath);
    let segments = path_segments(&logical);
    let expr = luau::service_instance_expr(constants::SERVICE_REPLICATED_STORAGE, &segments);
    format!("require({expr})")
}

/// Computes a Luau require-by-string path between two modules inside the same service.
pub fn compute_relative_luau_require(from_file: &Path, to_file: &Path) -> String {
    let from_is_init = is_init_file(from_file);
    let from_dir_parts = path_segments(from_file.parent().unwrap_or(Path::new("")));
    let to_parts = path_segments(&logical_key(to_file));

    // Inside `Foo/init.luau`, children under `Foo/` are addressed via `@self/...`.
    if from_is_init
        && to_parts.len() > from_dir_parts.len()
        && to_parts[..from_dir_parts.len()] == from_dir_parts[..]
    {
        let child_path = to_parts[from_dir_parts.len()..].join("/");
        return format!("@{}/{child_path}", constants::ALIAS_SELF);
    }

    // In Luau require-by-string, `Foo/init.luau` represents `Foo`, so `./` starts
    // at `Foo`'s parent directory.
    let base_parts: &[String] = if from_is_init && !from_dir_parts.is_empty() {
        &from_dir_parts[..from_dir_parts.len() - 1]
    } else {
        &from_dir_parts
    };

    let mut common = base_parts
        .iter()
        .zip(to_parts.iter())
        .take_while(|(a, b)| a == b)
        .count();

    // Luau require-by-string forbids bare `"."` and `".."` (requiring a `./`, `../`, or `@`
    // prefix plus a target segment). When a child module requires its own ancestor `init.luau`,
    // back up one extra segment so we emit `"../<parent>"` or `"../../<parent>"`.
    if common == to_parts.len() && common > 0 {
        common -= 1;
    }

    let ups = base_parts.len() - common;
    let remainder = &to_parts[common..];

    let mut segments = Vec::with_capacity(ups + remainder.len() + 1);
    if ups == 0 {
        segments.push(".".to_string());
    } else {
        for _ in 0..ups {
            segments.push("..".to_string());
        }
    }
    segments.extend(remainder.iter().cloned());

    segments.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_relative_luau_requires() {
        assert_eq!(
            compute_relative_luau_require(Path::new("A.luau"), Path::new("B.luau")),
            "./B"
        );
        assert_eq!(
            compute_relative_luau_require(
                Path::new("lobby/Queue.luau"),
                Path::new("core/Shop.luau")
            ),
            "../core/Shop"
        );
        assert_eq!(
            compute_relative_luau_require(
                Path::new("core/combat/init.luau"),
                Path::new("core/combat/Sword.luau")
            ),
            "@self/Sword"
        );
        assert_eq!(
            compute_relative_luau_require(
                Path::new("core/combat/init.luau"),
                Path::new("core/Math.luau")
            ),
            "./Math"
        );
        assert_eq!(
            compute_relative_luau_require(
                Path::new("core/combat/Sword.luau"),
                Path::new("core/combat/init.luau")
            ),
            "../combat"
        );
        assert_eq!(
            compute_relative_luau_require(
                Path::new("core/combat/sub/Blade.luau"),
                Path::new("core/combat/init.luau")
            ),
            "../../combat"
        );
    }
}
