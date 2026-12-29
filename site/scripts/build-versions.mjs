import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const siteDir = path.resolve(__dirname, '..');
const repoRoot = path.resolve(siteDir, '..');
const distDir = path.join(siteDir, 'dist');
const tmpRoot = path.join(siteDir, '.version-tmp');

function git(args, opts = {}) {
	return execFileSync('git', args, { cwd: repoRoot, encoding: 'utf8', ...opts });
}

function readWorkspaceVersion() {
	const cargoToml = fs.readFileSync(path.join(repoRoot, 'Cargo.toml'), 'utf8');
	const match = cargoToml.match(/\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"/m);
	if (!match) {
		throw new Error('Could not read [workspace.package].version from Cargo.toml');
	}
	return `v${match[1]}`;
}

function listDocsTags() {
	let raw = '';
	try {
		raw = git(['tag', '-l', 'v*', '--sort=-v:refname']).trim();
	} catch {
		return [];
	}
	if (!raw) return [];

	const tags = [];
	for (const tag of raw.split('\n').map((s) => s.trim()).filter(Boolean)) {
		try {
			const intro = git(['show', `${tag}:docs/index.md`], { stdio: ['ignore', 'pipe', 'ignore'] });
			if (intro && !intro.includes('Placeholder for an introduction')) {
				tags.push(tag);
			}
		} catch {
			// Tag predates docs/index.md (e.g. v0.1.0); skip cleanly.
		}
	}
	return tags;
}

async function readTagSidebar(tag, extractDir) {
	let navSrc;
	try {
		navSrc = git(['show', `${tag}:site/src/docs-nav.mjs`], {
			stdio: ['ignore', 'pipe', 'ignore'],
		});
	} catch {
		return null;
	}
	const navFile = path.join(extractDir, 'docs-nav.mjs');
	fs.writeFileSync(navFile, navSrc);
	const prevVersion = process.env.ROGRID_DOCS_VERSION;
	process.env.ROGRID_DOCS_VERSION = tag;
	try {
		const mod = await import(`${pathToFileURL(navFile).href}?t=${Date.now()}`);
		return mod.DEFAULT_SIDEBAR || mod.DOCS_SIDEBAR || null;
	} finally {
		if (prevVersion === undefined) {
			delete process.env.ROGRID_DOCS_VERSION;
		} else {
			process.env.ROGRID_DOCS_VERSION = prevVersion;
		}
	}
}

function extractTagDocs(tag) {
	const extractDir = path.join(tmpRoot, tag);
	fs.mkdirSync(extractDir, { recursive: true });
	const archive = execFileSync('git', ['archive', tag, 'docs'], {
		cwd: repoRoot,
		maxBuffer: 64 * 1024 * 1024,
	});
	execFileSync('tar', ['-x', '-C', extractDir], { input: archive });
	return extractDir;
}

function runAstroBuild(outDir, envOverrides) {
	const astroBin = path.join(siteDir, 'node_modules', '.bin', 'astro');
	execFileSync(astroBin, ['build', '--outDir', outDir], {
		cwd: siteDir,
		stdio: 'inherit',
		env: { ...process.env, ...envOverrides },
	});
}

async function main() {
	const latestVersion = readWorkspaceVersion();
	const docsTags = listDocsTags();

	const dropdownVersions = [
		{ version: latestVersion, href: '/docs/', latest: true },
		...docsTags
			.filter((tag) => tag !== latestVersion)
			.map((tag) => ({ version: tag, href: `/docs/${tag}/`, latest: false })),
	];
	const versionsJson = JSON.stringify(dropdownVersions);

	fs.rmSync(distDir, { recursive: true, force: true });
	fs.rmSync(tmpRoot, { recursive: true, force: true });
	fs.mkdirSync(distDir, { recursive: true });

	try {
		console.log(`\n==> Building latest docs (${latestVersion}) -> /docs/`);
		runAstroBuild(path.join(distDir, 'docs'), {
			ROGRID_DOCS_BASE: '/docs',
			ROGRID_DOCS_DIR: '../docs',
			ROGRID_DOCS_VERSION: latestVersion,
			ROGRID_DOCS_ARCHIVED: 'false',
			ROGRID_DOCS_VERSIONS_JSON: versionsJson,
		});

		for (const tag of docsTags) {
			console.log(`\n==> Building archived docs (${tag}) -> /docs/${tag}/`);
			const extractDir = extractTagDocs(tag);
			const sidebar = await readTagSidebar(tag, extractDir);
			const isArchived = tag !== latestVersion;
			const env = {
				ROGRID_DOCS_BASE: `/docs/${tag}`,
				ROGRID_DOCS_DIR: path.join(extractDir, 'docs'),
				ROGRID_DOCS_VERSION: tag,
				ROGRID_DOCS_ARCHIVED: isArchived ? 'true' : 'false',
				ROGRID_DOCS_NOINDEX: 'true',
				ROGRID_DOCS_VERSIONS_JSON: versionsJson,
			};
			if (sidebar) {
				env.ROGRID_DOCS_SIDEBAR_JSON = JSON.stringify(sidebar);
			}
			runAstroBuild(path.join(distDir, 'docs', tag), env);
		}

		// Redirect root `/` -> `/docs/` and surface the styled 404 page at root as well.
		fs.writeFileSync(path.join(distDir, '_redirects'), '/ /docs/ 302\n');
		const docs404 = path.join(distDir, 'docs', '404.html');
		if (fs.existsSync(docs404)) {
			fs.copyFileSync(docs404, path.join(distDir, '404.html'));
		}

		console.log(
			`\n==> Built ${1 + docsTags.length} docs version(s): latest=${latestVersion}` +
				(docsTags.length > 0 ? `, archived=[${docsTags.join(', ')}]` : ''),
		);
	} finally {
		fs.rmSync(tmpRoot, { recursive: true, force: true });
	}
}

await main();
