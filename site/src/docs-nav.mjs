// Single source of truth for sidebar ordering, site URL, and llms.txt generation.
export const SITE_URL = 'https://rogrid.dev';
export const DOCS_BASE = '/docs';
export const DOCS_TITLE = 'RoGrid';
export const DOCS_DESCRIPTION =
	'A Luau framework for Roblox games with typed remotes, synced state, and clear client/server boundaries.';

export const DOCS_SIDEBAR = [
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
