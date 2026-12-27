import { defineCollection } from 'astro:content';
import { glob } from 'astro/loaders';
import { docsSchema } from '@astrojs/starlight/schema';
import { DOCS_DIR } from './docs-nav.mjs';

export const collections = {
	docs: defineCollection({
		loader: glob({ pattern: '**/*.{md,mdx}', base: DOCS_DIR }),
		schema: docsSchema(),
	}),
};
