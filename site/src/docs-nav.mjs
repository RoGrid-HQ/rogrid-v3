import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, '../..');

function readWorkspaceVersion() {
	try {
		const cargoToml = fs.readFileSync(path.join(repoRoot, 'Cargo.toml'), 'utf8');
		const match = cargoToml.match(/\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m);
		if (match) return `v${match[1]}`;
	} catch {
		// Fall back if Cargo.toml is unavailable.
	}
	return 'v0.1.0';
}

// Single source of truth for sidebar ordering, site URL, version metadata, and llms.txt generation.
export const SITE_URL = 'https://v3.rogrid.dev';
export const DOCS_BASE = process.env.ROGRID_DOCS_BASE || '/docs';
export const DOCS_DIR = process.env.ROGRID_DOCS_DIR || '../docs';
export const DOCS_TITLE = 'RoGrid';
export const DOCS_DESCRIPTION =
	'A Luau framework for Roblox games with typed remotes, synced state, and clear client/server boundaries.';
export const DOCS_VERSION = process.env.ROGRID_DOCS_VERSION || readWorkspaceVersion();
export const DOCS_ARCHIVED = process.env.ROGRID_DOCS_ARCHIVED === 'true';
export const DOCS_NOINDEX = process.env.ROGRID_DOCS_NOINDEX === 'true' || DOCS_ARCHIVED;

/** @type {{ version: string, href: string, latest?: boolean }[]} */
export const DOCS_VERSIONS = process.env.ROGRID_DOCS_VERSIONS_JSON
	? JSON.parse(process.env.ROGRID_DOCS_VERSIONS_JSON)
	: [{ version: DOCS_VERSION, href: '/docs/', latest: true }];

export const DEFAULT_SIDEBAR = [
	{
		label: 'Getting Started',
		items: ['index', 'getting-started/installation', 'getting-started/first-project'],
	},
	{
		label: 'Core Concepts',
		items: ['concepts/project-structure', 'concepts/realms', 'concepts/imports'],
	},
	{
		label: 'Networking',
		items: ['networking/remotes', 'networking/validation', 'networking/checks'],
	},
	{
		label: 'State',
		items: ['state/scopes', 'state/watchers'],
	},
	{
		label: 'CLI & Tooling',
		items: ['tooling/cli', 'tooling/studio', 'tooling/editor'],
	},
	{
		label: 'Reference',
		items: ['reference/configuration', 'reference/diagnostics'],
	},
];

export const DOCS_SIDEBAR = process.env.ROGRID_DOCS_SIDEBAR_JSON
	? JSON.parse(process.env.ROGRID_DOCS_SIDEBAR_JSON)
	: DEFAULT_SIDEBAR;
