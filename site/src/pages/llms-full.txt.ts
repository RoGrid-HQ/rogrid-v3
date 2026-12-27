import type { APIRoute } from 'astro';
import { DOCS_DESCRIPTION, DOCS_SIDEBAR, DOCS_TITLE } from '../docs-nav.mjs';
import { getDocsById, pageMarkdownUrl, renderEntryMarkdown } from '../lib/llms';

export const GET: APIRoute = async () => {
	const docs = await getDocsById();
	const sections: string[] = [`# ${DOCS_TITLE}\n\n> ${DOCS_DESCRIPTION}`];

	for (const group of DOCS_SIDEBAR) {
		for (const slug of group.items) {
			const entry = docs.get(slug);
			if (!entry) continue;
			sections.push(`<!-- Source: ${pageMarkdownUrl(slug)} -->\n\n${renderEntryMarkdown(entry).trimEnd()}`);
		}
	}

	return new Response(`${sections.join('\n\n---\n\n')}\n`, {
		headers: { 'Content-Type': 'text/plain; charset=utf-8' },
	});
};
