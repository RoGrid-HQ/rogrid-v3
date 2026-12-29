//! Build the installed DataModel independently of the generated editor file paths.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use super::constants;
use super::ir::{Instance, InstancePath, Module};
use crate::compiler::layout::display_forward_slashes;
use crate::constants as common;

impl Instance {
    pub fn new(class: &str) -> Self {
        Self {
            class: class.into(),
            ..Self::default()
        }
    }

    pub fn collect_modules(
        &self,
        path: &mut InstancePath,
        modules: &mut BTreeMap<InstancePath, Module>,
    ) {
        if self.class == constants::ROJO_MODULE_CLASS
            && let Some(file) = &self.file
        {
            modules.insert(
                path.clone(),
                Module {
                    file: file.clone(),
                    ..Module::default()
                },
            );
        }
        for (name, child) in &self.children {
            path.push(name.clone());
            child.collect_modules(path, modules);
            path.pop();
        }
    }

    pub fn sourcemap(
        &self,
        name: &str,
        path: &mut InstancePath,
        modules: &BTreeMap<InstancePath, Module>,
    ) -> Value {
        let children: Vec<_> = self
            .children
            .iter()
            .map(|(name, child)| {
                path.push(name.clone());
                let value = child.sourcemap(name, path, modules);
                path.pop();
                value
            })
            .collect();
        let mut node = json!({"name": name, "className": self.class});
        node["children"] = Value::Array(children);
        // Only pure linkers move. Keep real modules mapped to their installed
        // location so script-relative imports and jump to definition keep working.
        let replacement = modules
            .get(path)
            .filter(|m| m.link.is_some())
            .and_then(|m| m.stub.as_ref());
        if let Some(file) = replacement.or(self.file.as_ref()) {
            node["filePaths"] = json!([display_forward_slashes(file)]);
        }
        node
    }
}

pub(super) fn mount(tree: &mut Instance, root: &Path, packages: &Path, service: &str) {
    let mut scan = Scan {
        root,
        packages,
        active: BTreeSet::new(),
    };
    let mut node = Instance::new(service);
    if let Some((_, installed)) = scan.directory(packages) {
        node.children
            .insert(constants::PACKAGES_MOUNT_FOLDER.into(), installed);
        tree.children.insert(service.into(), node);
    }
}

struct Scan<'a> {
    root: &'a Path,
    packages: &'a Path,
    active: BTreeSet<PathBuf>,
}

/// Blank JSONC trivia in place. A comma remains pending across whitespace
/// and comments, but never across a string (including escaped quotes).
fn jsonc(mut bytes: Vec<u8>) -> Option<Value> {
    let mut i = 0;
    let mut comma = None;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                comma = None;
                i += 1;
                while bytes.get(i)? != &b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                let start = i;
                while i < bytes.len() && !matches!(bytes[i], b'\r' | b'\n') {
                    i += 1;
                }
                bytes[start..i].fill(b' ');
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let start = i;
                i += 2;
                i += bytes[i..].windows(2).position(|pair| pair == b"*/")? + 2;
                bytes[start..i].fill(b' ');
                continue;
            }
            b',' => comma = Some(i),
            b'}' | b']' => {
                if let Some(index) = comma.take() {
                    bytes[index] = b' ';
                }
            }
            c if c.is_ascii_whitespace() => {}
            _ => comma = None,
        }
        i += 1;
    }
    serde_json::from_slice(&bytes).ok()
}

impl Scan<'_> {
    fn json(&self, file: &Path) -> Option<Value> {
        let path = self.root.join(file);
        if !fs::symlink_metadata(&path).ok()?.is_file() {
            return None;
        }
        jsonc(fs::read(path).ok()?)
    }

    fn directory(&mut self, dir: &Path) -> Option<(Option<String>, Instance)> {
        if !self.active.insert(dir.to_path_buf()) {
            return None;
        }
        let node = self
            .project(&dir.join(common::ROJO_PROJECT_FILE_NAME))
            .unwrap_or_else(|| (None, self.contents(dir)));
        self.active.remove(dir);
        Some(node)
    }

    fn project(&mut self, path: &Path) -> Option<(Option<String>, Instance)> {
        let dir = path.parent()?;
        let project = self.json(path)?;
        let tree = project.get("tree").filter(|tree| tree.is_object())?;
        if !self.active.insert(path.to_path_buf()) {
            return None;
        }
        let name = project
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned);
        let node = self.project_node(dir, tree, None);
        self.active.remove(path);
        Some((name, node))
    }

    /// The mount itself may be a symlink. Stay below it, checking every
    /// component (including those before '..') for additional links.
    fn project_path(&self, dir: &Path, raw: &str) -> Option<PathBuf> {
        let mut path = dir.to_path_buf();
        for part in Path::new(raw).components() {
            match part {
                Component::CurDir => continue,
                Component::ParentDir if path != self.packages => {
                    path.pop();
                }
                Component::Normal(name) => path.push(name),
                _ => return None,
            }
            if path != self.packages
                && fs::symlink_metadata(self.root.join(&path))
                    .ok()?
                    .is_symlink()
            {
                return None;
            }
        }
        Some(path)
    }

    fn project_node(&mut self, dir: &Path, spec: &Value, base: Option<Instance>) -> Instance {
        let mut node = spec
            .get("$path")
            .and_then(|path| path.as_str().or_else(|| path.get("optional")?.as_str()))
            .and_then(|raw| self.project_path(dir, raw))
            .and_then(|path| {
                if path == dir {
                    return Some(self.contents(&path));
                }
                let meta = fs::symlink_metadata(self.root.join(&path)).ok()?;
                if meta.is_file() {
                    if path
                        .file_name()?
                        .to_str()?
                        .ends_with(constants::ROJO_PROJECT_SUFFIX)
                    {
                        return self.project(&path).map(|(_, node)| node);
                    }
                    self.file(&path).map(|(_, node)| node)
                } else if meta.is_dir() {
                    self.directory(&path).map(|(_, node)| node)
                } else {
                    None
                }
            })
            .or(base)
            .unwrap_or_else(|| Instance::new(constants::ROJO_FOLDER_CLASS));
        if let Some(class) = spec.get("$className").and_then(Value::as_str) {
            node.class = class.into();
        }
        if let Some(obj) = spec.as_object() {
            for (name, child) in obj {
                if !name.starts_with('$') && child.is_object() {
                    let child = self.project_node(dir, child, node.children.remove(name));
                    node.children.insert(name.clone(), child);
                }
            }
        }
        node
    }

    fn contents(&mut self, dir: &Path) -> Instance {
        let mut node = Instance::new(constants::ROJO_FOLDER_CLASS);
        let Ok(entries) = fs::read_dir(self.root.join(dir)) else {
            return node;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let (Ok(name), Ok(kind)) = (entry.file_name().into_string(), entry.file_type()) else {
                continue;
            };
            let path = dir.join(&name);
            if kind.is_dir()
                && let Some((project_name, child)) = self.directory(&path)
            {
                let name = project_name.unwrap_or(name);
                if let Some(existing) = node.children.get_mut(&name) {
                    existing.children.extend(child.children);
                } else {
                    node.children.insert(name, child);
                }
            } else if kind.is_file()
                && let Some((stem, mut child)) = self.file(&path)
            {
                if stem == "init" && is_luau(&path) {
                    node.class = child.class;
                    node.file = child.file;
                } else {
                    if let Some(folder) = node.children.remove(stem) {
                        child.children.extend(folder.children);
                    }
                    node.children.insert(stem.into(), child);
                }
            }
        }
        self.apply_meta(&mut node, &dir.join(common::ROJO_META_FILE_NAME));
        node
    }

    fn apply_meta(&self, node: &mut Instance, path: &Path) {
        if let Some(meta) = self.json(path)
            && let Some(class) = meta.get("className").and_then(Value::as_str)
        {
            node.class = class.into();
        }
    }

    fn file<'a>(&self, path: &'a Path) -> Option<(&'a str, Instance)> {
        let name = path.file_name()?.to_str()?;
        if name.ends_with(constants::ROJO_META_SUFFIX)
            || name.ends_with(constants::ROJO_PROJECT_SUFFIX)
            || name.ends_with(common::ROJO_MODEL_SUFFIX)
        {
            return None;
        }
        let stem = path.file_stem()?.to_str()?;
        let (stem, class) = match path.extension()?.to_str()? {
            common::LUAU_EXTENSION | common::LUA_EXTENSION => {
                if stem.ends_with(constants::ROJO_PLUGIN_SUFFIX) {
                    return None;
                } else if let Some(name) = stem.strip_suffix(constants::ROJO_SERVER_SUFFIX) {
                    (name, constants::ROJO_SCRIPT_CLASS)
                } else if let Some(name) = stem.strip_suffix(constants::ROJO_CLIENT_SUFFIX) {
                    (name, constants::ROJO_LOCAL_SCRIPT_CLASS)
                } else {
                    (stem, constants::ROJO_MODULE_CLASS)
                }
            }
            ext if common::PACKAGE_DATA_EXTENSIONS.contains(&ext) => {
                (stem, constants::ROJO_MODULE_CLASS)
            }
            common::PACKAGE_TEXT_EXTENSION => (stem, constants::ROJO_STRING_VALUE_CLASS),
            common::PACKAGE_LOCALIZATION_EXTENSION => {
                (stem, constants::ROJO_LOCALIZATION_TABLE_CLASS)
            }
            _ => return None,
        };
        let mut node = Instance::new(class);
        node.file = Some(path.to_path_buf());
        self.apply_meta(
            &mut node,
            &path.with_file_name(format!("{stem}{}", constants::ROJO_META_SUFFIX)),
        );
        Some((stem, node))
    }
}

pub(super) fn is_luau(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some(common::LUAU_EXTENSION | common::LUA_EXTENSION)
    )
}
