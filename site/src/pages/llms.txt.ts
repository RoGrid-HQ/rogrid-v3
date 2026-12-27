import type { APIRoute } from 'astro';
import { DOCS_BASE, DOCS_DESCRIPTION, DOCS_SIDEBAR, DOCS_TITLE, SITE_URL } from '../docs-nav.mjs';
import { getDocsById, pageMarkdownUrl } from '../lib/llms';

export const GET: APIRoute = async () => {
	const docs = await getDocsById();
	const lines: string[] = [
		`# ${DOCS_TITLE}`,
		'',
		`> ${DOCS_DESCRIPTION}`,
		'',
	];

	for (const group of DOCS_SIDEBAR) {
		lines.push(`## ${group.label}`, '');
		for (const slug of group.items) {
			const entry = docs.get(slug);
			if (!entry) continue;
			const desc = entry.data.description ? `: ${entry.data.description}` : '';
			lines.push(`- [${entry.data.title}](${pageMarkdownUrl(slug)})${desc}`);
		}
		lines.push('');
	}

	lines.push(
		'## Optional',
		'',
		`- [Complete documentation](${SITE_URL}${DOCS_BASE}/llms-full.txt): All documentation pages combined into a single Markdown file.`,
		'',
	);

	return new Response(lines.join('\n'), {
		headers: { 'Content-Type': 'text/plain; charset=utf-8' },
	});
};
