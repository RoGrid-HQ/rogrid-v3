pub mod discover;
pub mod ir;

use crate::compiler::diagnostics::Diagnostics;
use crate::compiler::feature::Feature;
use crate::compiler::features::packages::ir::PackagesIr;
use crate::compiler::ir::{ParsedFile, ProjectIr, ServiceMount};
use crate::constants;

pub struct PackagesFeature;

impl Feature for PackagesFeature {
    fn name(&self) -> &'static str {
        "packages"
    }

    fn init(&self, project: &mut ProjectIr) {
        discover::init(project);
    }

    fn extract(&self, file: &ParsedFile, project: &mut ProjectIr, _diagnostics: &mut Diagnostics) {
        let pkg_prefix = format!("@{}/", constants::ALIAS_PKG);
        let server_pkg_prefix = format!("@{}/", constants::ALIAS_SERVER_PKG);

        let mut imports_shared = false;
        let mut imports_server = false;

        for target in file.ast.requires.iter().map(|r| r.target.as_str()).chain(
            file.ast
                .require_bindings
                .iter()
                .map(|rb| rb.target.as_str()),
        ) {
            if target.starts_with(&pkg_prefix) {
                imports_shared = true;
            } else if target.starts_with(&server_pkg_prefix) {
                imports_server = true;
            }
        }

        if !imports_shared && !imports_server {
            return;
        }

        let (shared_dir, server_dir) = {
            let pkg_ir = project.features.get_or_default::<PackagesIr>();
            (pkg_ir.shared_dir.clone(), pkg_ir.server_dir.clone())
        };

        // Mount shared packages when `@pkg/...` is imported, OR when `@server-pkg/...`
        // is imported and a shared package directory exists (server packages frequently
        // link into `game.ReplicatedStorage.Packages` for shared dependencies).
        if (imports_shared || imports_server)
            && let Some(dir) = shared_dir
        {
            project.add_service_mount(
                file.source.scope.clone(),
                ServiceMount {
                    service: constants::SERVICE_REPLICATED_STORAGE.to_string(),
                    instance_name: constants::PACKAGES_MOUNT_FOLDER.to_string(),
                    target_path: dir,
                },
            );
        }

        if imports_server && let Some(dir) = server_dir {
            project.add_service_mount(
                file.source.scope.clone(),
                ServiceMount {
                    service: constants::SERVICE_SERVER_SCRIPT_SERVICE.to_string(),
                    instance_name: constants::PACKAGES_MOUNT_FOLDER.to_string(),
                    target_path: dir,
                },
            );
        }
    }

    fn validate(&self, project: &mut ProjectIr, diagnostics: &mut Diagnostics) {
        let Some(pkg_ir) = project.features.get::<PackagesIr>() else {
            return;
        };

        for err in &pkg_ir.init_diagnostics {
            diagnostics.error(err.code, err.message.clone(), err.file.clone(), None);
        }

        let has_shared = pkg_ir.shared_dir.is_some();
        let has_server = pkg_ir.server_dir.is_some();
        for err in
            discover::validate_package_manager_configs(&project.root_dir, has_shared, has_server)
        {
            diagnostics.error(err.code, err.message, err.file, None);
        }
    }
}
