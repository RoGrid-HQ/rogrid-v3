use std::path::{Path, PathBuf};

use rogrid_luau::{Position, Span};

use crate::compiler::features::imports::resolve::{is_init_file, logical_key};
use crate::compiler::ir::{ModuleIr, Realm, Scope};
use crate::constants;

pub struct TextEdit {
    pub span: Span,
    pub replacement: String,
}

/// Returns a module's path inside `<Service>/RoGrid/`.
pub fn service_subpath(module: &ModuleIr, is_multi_place: bool) -> PathBuf {
    if !is_multi_place {
        return module.module_path.clone();
    }

    match &module.scope {
        Scope::Root => PathBuf::from(constants::MULTI_PLACE_CORE_FOLDER).join(&module.module_path),
        Scope::Group(group) => PathBuf::from(constants::GROUPS_DIR_NAME)
            .join(group)
            .join(&module.module_path),
        Scope::Place(place) => PathBuf::from(place).join(&module.module_path),
    }
}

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
        return format!("require(\"{rel}\")");
    }

    // Cross-realm validated requires always target `Realm::Shared` (`ReplicatedStorage`).
    debug_assert_eq!(target.realm, Realm::Shared);
    let mut expr = format!(
        "game:GetService(\"{}\").{}",
        constants::SERVICE_REPLICATED_STORAGE,
        constants::ROGRID_SERVICE_FOLDER
    );

    let logical = logical_key(&target_subpath);
    for segment in path_segments(&logical) {
        append_luau_index(&mut expr, &segment);
    }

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
        return format!("@self/{child_path}");
    }

    // In Luau require-by-string, `Foo/init.luau` represents `Foo`, so `./` starts
    // at `Foo`'s parent directory.
    let base_parts: &[String] = if from_is_init && !from_dir_parts.is_empty() {
        &from_dir_parts[..from_dir_parts.len() - 1]
    } else {
        &from_dir_parts
    };

    let common = base_parts
        .iter()
        .zip(to_parts.iter())
        .take_while(|(a, b)| a == b)
        .count();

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

/// Applies non-overlapping `TextEdit`s to `source` while preserving formatting and line numbers.
pub fn apply_edits(source: &str, mut edits: Vec<TextEdit>) -> String {
    if edits.is_empty() {
        return source.to_string();
    }

    let line_starts = compute_line_starts(source);
    let mut byte_edits: Vec<(usize, usize, String)> = edits
        .drain(..)
        .filter_map(|edit| {
            let start = position_to_byte(&line_starts, source.len(), edit.span.begin)?;
            let end = position_to_byte(&line_starts, source.len(), edit.span.end)?;
            (start <= end).then_some((start, end, edit.replacement))
        })
        .collect();

    // Sort descending by start offset so earlier offsets stay valid during replacement.
    byte_edits.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut output = source.to_string();
    for (start, end, replacement) in byte_edits {
        output.replace_range(start..end, &replacement);
    }
    output
}

fn compute_line_starts(source: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (idx, byte) in source.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn position_to_byte(line_starts: &[usize], source_len: usize, pos: Position) -> Option<usize> {
    let line_start = *line_starts.get(pos.line as usize)?;
    let offset = line_start.checked_add(pos.column as usize)?;
    (offset <= source_len).then_some(offset)
}

fn path_segments(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

fn append_luau_index(buf: &mut String, name: &str) {
    if is_luau_identifier(name) {
        buf.push('.');
        buf.push_str(name);
    } else {
        buf.push_str("[\"");
        for ch in name.chars() {
            match ch {
                '\\' => buf.push_str("\\\\"),
                '"' => buf.push_str("\\\""),
                other => buf.push(other),
            }
        }
        buf.push_str("\"]");
    }
}

fn is_luau_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return false;
    }
    !matches!(
        s,
        "and"
            | "break"
            | "do"
            | "else"
            | "elseif"
            | "end"
            | "false"
            | "for"
            | "function"
            | "if"
            | "in"
            | "local"
            | "nil"
            | "not"
            | "or"
            | "repeat"
            | "return"
            | "then"
            | "true"
            | "until"
            | "while"
    )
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
    }
}
