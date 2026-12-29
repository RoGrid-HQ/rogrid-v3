use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::constants;
use crate::hash::sha256_hex;

include!(concat!(env!("OUT_DIR"), "/plugin_sources.rs"));

#[derive(Default)]
struct FolderNode<'a> {
    modules: BTreeMap<String, &'a str>,
    folders: BTreeMap<String, FolderNode<'a>>,
}

impl<'a> FolderNode<'a> {
    fn insert(&mut self, segments: &[&str], source: &'a str) {
        match segments {
            [] => {}
            [file] => {
                let name = file.strip_suffix(".luau").unwrap_or(file).to_string();
                self.modules.insert(name, source);
            }
            [dir, rest @ ..] => {
                self.folders
                    .entry((*dir).to_string())
                    .or_default()
                    .insert(rest, source);
            }
        }
    }
}

/// Deterministic SHA-256 hex digest of all normalized plugin source files.
pub fn plugin_content_hash() -> String {
    let mut material = Vec::new();
    for (rel_path, source) in PLUGIN_FILES {
        material.extend_from_slice(rel_path.as_bytes());
        material.push(0);
        let normalized = normalize_lf(source);
        material.extend_from_slice(normalized.as_bytes());
        material.push(0);
    }
    sha256_hex(&material)
}

/// Builds the complete Roblox `.rbxmx` XML document for the RoGrid Studio Companion Plugin.
///
/// Maps `plugin/init.server.luau` to the root `Script("RoGrid")` and all sibling/nested
/// `.luau` modules to child `ModuleScript` and `Folder` instances so `@self/...`, `./...`,
/// and `../...` resolves identically in both `luau-lsp` and Roblox Studio.
pub fn build_plugin_rbxmx() -> Result<String, String> {
    let mut init_source: Option<&str> = None;
    let mut root_tree = FolderNode::default();

    for (rel_path, source) in PLUGIN_FILES {
        if *rel_path == constants::PLUGIN_INIT_FILE {
            init_source = Some(source);
            continue;
        }
        let segments: Vec<&str> = rel_path.split('/').collect();
        root_tree.insert(&segments, source);
    }

    let Some(init_source) = init_source else {
        return Err(format!(
            "missing plugin entrypoint `{}` in embedded plugin sources",
            constants::PLUGIN_INIT_FILE
        ));
    };

    let hash = plugin_content_hash();
    let version = env!("CARGO_PKG_VERSION");

    let mut xml = String::with_capacity(16 * 1024);
    xml.push_str("<roblox version=\"4\">\n");
    let _ = writeln!(
        xml,
        "  <!-- {} hash={} version={} -->",
        constants::PLUGIN_MARKER,
        hash,
        version
    );
    xml.push_str("  <Item class=\"Script\">\n");
    xml.push_str("    <Properties>\n");
    let _ = writeln!(
        xml,
        "      <string name=\"Name\">{}</string>",
        escape_xml(constants::PLUGIN_ROOT_NAME)
    );
    xml.push_str("      <ProtectedString name=\"Source\">");
    write_cdata(&mut xml, &normalize_lf(init_source));
    xml.push_str("</ProtectedString>\n");
    xml.push_str("    </Properties>\n");

    write_folder_children(&mut xml, &root_tree, 4);

    xml.push_str("  </Item>\n");
    xml.push_str("</roblox>\n");
    Ok(xml)
}

/// Extracts the embedded RoGrid content hash from an existing `.rbxmx` file if and only if
/// the file carries RoGrid's ownership marker. Returns `None` for foreign/corrupted files.
pub fn parse_installed_hash(contents: &str) -> Option<String> {
    for line in contents.lines().take(5) {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("<!-- ") else {
            continue;
        };
        let Some(body) = rest.strip_suffix(" -->") else {
            continue;
        };
        let mut parts = body.split_whitespace();
        if parts.next() != Some(constants::PLUGIN_MARKER) {
            continue;
        }
        for token in parts {
            if let Some(hash) = token.strip_prefix("hash=")
                && hash.len() == 64
                && hash.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Some(hash.to_string());
            }
        }
    }
    None
}

fn write_folder_children(xml: &mut String, node: &FolderNode<'_>, indent: usize) {
    let pad = " ".repeat(indent);
    let inner_pad = " ".repeat(indent + 2);
    let prop_pad = " ".repeat(indent + 4);

    for (name, source) in &node.modules {
        let _ = writeln!(xml, "{pad}<Item class=\"ModuleScript\">");
        let _ = writeln!(xml, "{inner_pad}<Properties>");
        let _ = writeln!(
            xml,
            "{prop_pad}<string name=\"Name\">{}</string>",
            escape_xml(name)
        );
        let _ = write!(xml, "{prop_pad}<ProtectedString name=\"Source\">");
        write_cdata(xml, &normalize_lf(source));
        xml.push_str("</ProtectedString>\n");
        let _ = writeln!(xml, "{inner_pad}</Properties>");
        let _ = writeln!(xml, "{pad}</Item>");
    }

    for (name, child) in &node.folders {
        let _ = writeln!(xml, "{pad}<Item class=\"Folder\">");
        let _ = writeln!(xml, "{inner_pad}<Properties>");
        let _ = writeln!(
            xml,
            "{prop_pad}<string name=\"Name\">{}</string>",
            escape_xml(name)
        );
        let _ = writeln!(xml, "{inner_pad}</Properties>");
        write_folder_children(xml, child, indent + 2);
        let _ = writeln!(xml, "{pad}</Item>");
    }
}

fn normalize_lf(input: &str) -> String {
    input.replace("\r\n", "\n").replace('\r', "\n")
}

fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn write_cdata(out: &mut String, text: &str) {
    out.push_str("<![CDATA[");
    let mut first = true;
    for part in text.split("]]>") {
        if !first {
            out.push_str("]]]]><![CDATA[>");
        }
        out.push_str(part);
        first = false;
    }
    out.push_str("]]>");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_rbxmx_with_root_script_and_nested_modules() {
        let xml = build_plugin_rbxmx().expect("build rbxmx");
        assert!(xml.starts_with("<roblox version=\"4\">\n"));
        assert!(xml.contains("<Item class=\"Script\">"));
        assert!(xml.contains("<string name=\"Name\">RoGrid</string>"));
        assert!(xml.contains("<Item class=\"Folder\">"));
        assert!(xml.contains("<string name=\"Name\">ui</string>"));
        assert!(xml.contains("<string name=\"Name\">modes</string>"));
        assert!(xml.contains("<string name=\"Name\">widget</string>"));
        for name in ["live", "playServer"] {
            assert!(xml.contains(&format!("<string name=\"Name\">{name}</string>")));
        }
        assert!(!xml.contains("playClient"));
        assert_eq!(parse_installed_hash(&xml), Some(plugin_content_hash()));
    }

    #[test]
    fn splits_cdata_end_marker_cleanly() {
        let mut out = String::new();
        write_cdata(&mut out, "local s = \"]]>\"");
        assert_eq!(out, "<![CDATA[local s = \"]]]]><![CDATA[>\"]]>");
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn rejects_foreign_rbxmx_marker() {
        assert_eq!(
            parse_installed_hash("<roblox version=\"4\"><Item class=\"Script\"/></roblox>"),
            None
        );
    }

    #[test]
    fn all_embedded_plugin_luau_files_parse_strictly_without_any_casts() {
        assert!(!PLUGIN_FILES.is_empty());
        for (rel_path, source) in PLUGIN_FILES {
            crate::strict::assert_strict_luau_source(rel_path, source);
        }
    }

    #[test]
    fn plugin_transport_accepts_sync_tool_wire_names() {
        use crate::config::SyncTool;

        let (_, transport) = PLUGIN_FILES
            .iter()
            .find(|(path, _)| *path == "transport.luau")
            .expect("plugin/transport.luau must exist");
        for tool in [SyncTool::Rojo, SyncTool::Argon] {
            assert!(transport.contains(&format!("tool == {:?}", tool.as_str())));
        }
    }

    #[test]
    fn studio_modes_match_companion() {
        let (_, types) = PLUGIN_FILES
            .iter()
            .find(|(path, _)| *path == "types.luau")
            .unwrap();
        let modes = types
            .lines()
            .find_map(|line| line.strip_prefix("export type StudioMode = "))
            .unwrap();
        let modes = modes
            .split('|')
            .map(|s| s.trim().trim_matches('"'))
            .collect::<Vec<_>>();
        assert_eq!(modes, constants::COMPANION_ALLOWED_MODES);
    }

    #[test]
    fn runtime_consumers_keep_compiler_features_private() {
        fn check(dir: &std::path::Path) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    check(&path);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    let source = std::fs::read_to_string(&path).unwrap();
                    let compact = source
                        .split_whitespace()
                        .collect::<String>()
                        .replace("::{", "::");
                    assert!(
                        !compact.contains(concat!("compiler", "::features")),
                        "{}",
                        path.display()
                    );
                    for statement in compact.split(';') {
                        assert!(
                            !(statement.contains("compiler::")
                                && statement.contains(concat!(",", "features"))),
                            "{}",
                            path.display()
                        );
                    }
                }
            }
        }
        for dir in ["companion", "mcp", "plugin", "sync"] {
            check(
                &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("src")
                    .join(dir),
            );
        }
    }

    #[test]
    fn plugin_config_wire_constants_match_rust_constants() {
        let (_, config_src) = PLUGIN_FILES
            .iter()
            .find(|(path, _)| *path == "config.luau")
            .expect("plugin/config.luau must exist");

        let values = config_src
            .lines()
            .filter_map(|line| {
                let (key, value) = line.trim().strip_suffix(',')?.split_once(" = ")?;
                Some((key, value))
            })
            .collect::<BTreeMap<_, _>>();
        macro_rules! compare{($($key:ident=>$name:ident),* $(,)?)=>{$(
            assert_eq!(values[stringify!($key)],format!("{:?}",constants::$name),"{}",stringify!($key));
        )*};}
        compare! {
            PROTOCOL_VERSION=>COMPANION_PROTOCOL_VERSION,DEFAULT_PORT=>DEFAULT_COMPANION_PORT,WS_PATH=>COMPANION_WS_PATH,
            HANDSHAKE_TIMEOUT_SEC=>COMPANION_HANDSHAKE_TIMEOUT_SECS,ROGRID_FOLDER_NAME=>ROGRID_SERVICE_FOLDER,
            ATTR_PROJECT=>ATTR_ROGRID_PROJECT,ATTR_PLACE=>ATTR_ROGRID_PLACE,ATTR_BUILD=>ATTR_ROGRID_BUILD,
        }
        macro_rules! shared{($($key:ident),*)=>{compare!{$($key=>$key),*}};}
        shared!(
            GENERATED_INSPECTOR_MODULE,
            LIVE_FOLDER,
            LIVE_READ,
            LIVE_BATCH,
            LIVE_ATTR_RUN,
            LIVE_ATTR_MIXED,
            LIVE_ATTR_VERSION,
            LIVE_BUILD_BYTES,
            LIVE_GUID_CHARS,
            LIVE_SAFE_INTEGER,
            COMPANION_MAX_WS_FRAME_BYTES,
            SNAPSHOT_RETRY_MS
        );
    }
}
