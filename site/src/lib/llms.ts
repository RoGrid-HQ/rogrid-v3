import { getCollection, type CollectionEntry } from 'astro:content';
import { DOCS_BASE, SITE_URL } from '../docs-nav.mjs';

export function pageMarkdownUrl(id: string): string {
	const slug = id.replace(/\.mdx?$/, '');
	return `${SITE_URL}${DOCS_BASE}/${slug}.md`;
}

/** Normalize Starlight asides and internal links into portable Markdown for LLMs. */
export function renderEntryMarkdown(entry: CollectionEntry<'docs'>): string {
	const body = (entry.body ?? '')
		.replace(/^:::(tip|note|caution|danger)(?:\[([^\]]*)\])?\s*\n([\s\S]*?)^:::\s*$/gm, (_, kind, title, inner) => {
			const label = title || kind.charAt(0).toUpperCase() + kind.slice(1);
			const quoted = inner
				.trim()
				.split('\n')
				.map((line: string) => (line.length > 0 ? `> ${line}` : '>'))
				.join('\n');
			return `> **${label}**\n>\n${quoted}`;
		})
		.replace(/\]\((\/(?!\/)[^)#\s]+?)\/?(#[^)\s]+)?\)/g, (_, path: string, hash = '') => {
			if (path === DOCS_BASE || path.startsWith(`${DOCS_BASE}/`)) {
				return `](${SITE_URL}${path}${hash})`;
			}
			const clean = path === '/' ? 'index' : path.replace(/^\/|\/$/g, '');
			return `](${SITE_URL}${DOCS_BASE}/${clean}.md${hash})`;
		})
		.trim();

	const header = [`# ${entry.data.title}`];
	if (entry.data.description) {
		header.push('', `> ${entry.data.description}`);
	}
	return `${header.join('\n')}\n\n${body}\n`;
}

export async function getDocsById(): Promise<Map<string, CollectionEntry<'docs'>>> {
	const entries = await getCollection('docs');
	return new Map(entries.map((entry) => [entry.id.replace(/\.mdx?$/, ''), entry]));
}
