import type { APIRoute, GetStaticPaths } from 'astro';
import { getCollection, type CollectionEntry } from 'astro:content';
import { renderEntryMarkdown } from '../lib/llms';

export const getStaticPaths: GetStaticPaths = async () => {
	const entries = await getCollection('docs');
	return entries.map((entry) => ({
		params: { slug: entry.id.replace(/\.mdx?$/, '') },
		props: { entry },
	}));
};

export const GET: APIRoute = ({ props }) => {
	const { entry } = props as { entry: CollectionEntry<'docs'> };
	return new Response(renderEntryMarkdown(entry), {
		headers: { 'Content-Type': 'text/markdown; charset=utf-8' },
	});
};
