// @ts-check
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';
import {
	DOCS_BASE,
	DOCS_DESCRIPTION,
	DOCS_DIR,
	DOCS_SIDEBAR,
	DOCS_TITLE,
	DOCS_VERSION,
	SITE_URL,
} from './src/docs-nav.mjs';

process.env.ROGRID_DOCS_VERSION ??= DOCS_VERSION;

/** Prepend `DOCS_BASE` to root-relative internal doc links so Markdown stays portable across versions. */
/** @type {import('astro').AstroIntegration} */
const baseLinks = {
	name: 'rogrid-base-links',
	hooks: {
		'astro:config:setup'({ config }) {
			/** @type {any} */
			const processor = config.markdown?.processor;
			if (Array.isArray(processor?.options?.mdastPlugins)) {
				processor.options.mdastPlugins.push({
					name: 'rogrid-base-links',
					/** @param {any} node */
					link(node) {
						if (
							typeof node.url === 'string' &&
							node.url.startsWith('/') &&
							!node.url.startsWith('//') &&
							node.url !== DOCS_BASE &&
							!node.url.startsWith(`${DOCS_BASE}/`)
						) {
							return { ...node, url: `${DOCS_BASE}${node.url}` };
						}
					},
				});
			}
		},
	},
};

export default defineConfig({
	site: SITE_URL,
	base: DOCS_BASE,
	output: 'static',
	integrations: [
		baseLinks,
		starlight({
			title: DOCS_TITLE,
			description: DOCS_DESCRIPTION,
			favicon: '/rogrid.svg',
			markdown: { processedDirs: [DOCS_DIR] },
			components: {
				Head: './src/components/Head.astro',
				SiteTitle: './src/components/SiteTitle.astro',
				PageTitle: './src/components/PageTitle.astro',
				ThemeSelect: './src/components/ThemeSelect.astro',
			},
			customCss: ['./src/styles/custom.css'],
			sidebar: DOCS_SIDEBAR,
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
