use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::constants;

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

/// Minimal pure-Rust SHA-256 (FIPS 180-4) for deterministic plugin content hashing.
fn sha256_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = input.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (slot, bytes) in w.iter_mut().take(16).zip(chunk.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*bytes);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        let _ = write!(hex, "{word:08x}");
    }
    hex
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
            assert!(
                source.trim_start().starts_with("--!strict"),
                "plugin file `{rel_path}` must start with `--!strict`"
            );
            assert!(
                !source.contains(":: any"),
                "plugin file `{rel_path}` must not contain `:: any`"
            );
            let parsed = rogrid_luau::parse(source);
            assert!(
                parsed.errors.is_empty(),
                "plugin file `{rel_path}` failed to parse: {:?}",
                parsed.errors
            );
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
    fn plugin_config_wire_constants_match_rust_constants() {
        let (_, config_src) = PLUGIN_FILES
            .iter()
            .find(|(path, _)| *path == "config.luau")
            .expect("plugin/config.luau must exist");

        assert!(config_src.contains(&format!(
            "PROTOCOL_VERSION = {},",
            constants::COMPANION_PROTOCOL_VERSION
        )));
        assert!(config_src.contains(&format!(
            "DEFAULT_PORT = {},",
            constants::DEFAULT_COMPANION_PORT
        )));
        assert!(config_src.contains(&format!(
            "HANDSHAKE_TIMEOUT_SEC = {},",
            constants::COMPANION_HANDSHAKE_TIMEOUT_SECS
        )));
        assert!(config_src.contains(&format!("WS_PATH = {:?},", constants::COMPANION_WS_PATH)));
        assert!(config_src.contains(&format!(
            "ROGRID_FOLDER_NAME = {:?},",
            constants::ROGRID_SERVICE_FOLDER
        )));
        assert!(config_src.contains(&format!(
            "ATTR_PROJECT = {:?},",
            constants::ATTR_ROGRID_PROJECT
        )));
        assert!(config_src.contains(&format!("ATTR_PLACE = {:?},", constants::ATTR_ROGRID_PLACE)));
    }
}
