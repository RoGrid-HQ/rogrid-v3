// @ts-check
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

export default defineConfig({
	output: 'static',
	integrations: [
		starlight({
			title: 'RoGrid',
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
