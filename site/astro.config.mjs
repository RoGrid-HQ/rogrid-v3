// @ts-check
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

export default defineConfig({
	output: 'static',
	integrations: [
		starlight({
			title: 'RoGrid',
			favicon: '/rogrid.svg',
			components: {
				Head: './src/components/Head.astro',
				SiteTitle: './src/components/SiteTitle.astro',
				PageTitle: './src/components/PageTitle.astro',
				ThemeSelect: './src/components/ThemeSelect.astro',
			},
			customCss: ['./src/styles/custom.css'],
			markdown: { processedDirs: ['../docs'] },
			sidebar: [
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
			],
			social: [
				{
					icon: 'github',
					label: 'GitHub',
					href: 'https://github.com/RoGrid-HQ/rogrid-v3',
				},
			],
		}),
	],
});
