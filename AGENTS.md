# AGENTS.md

RoGrid is a strict-Luau framework and compiler for Roblox games. Developers write normal Luau modules while the `rogrid` CLI compiles the client/server boundary, runtime validation, realm isolation, and editor type definitions—eliminating manual RemoteEvent plumbing and boilerplate.

You can think of RoGrid as a compiler-driven meta-framework for Roblox (similar in spirit to SvelteKit, Next.js, or tRPC on the web), replacing hand-wired remotes, duplicated types, and glue code with plain Luau.

## Modifying This File

- Any changes to `AGENTS.md` require explicit user approval.
- Before making any edit to `AGENTS.md`, you must always show the exact proposed changes to the user and wait for approval.
- Proactively propose updates to `AGENTS.md` whenever you introduce a new subsystem, architectural boundary, or convention worth codifying—or when an existing rule becomes outdated.

## Syntax Changes

- Any syntax change, addition, or removal requires explicit user approval before implementation.
- Never silently invent, alter, extend, deprecate, or remove syntax (including language/DSL syntax, keywords, operators, attributes, annotations, config/schema syntax, or public API syntax)—even to fix a bug or work around an issue.
- Whenever a syntax change seems needed, stop and present a proposal to the user first, clearly stating:
  - What is being added, changed, or removed
  - Why it is needed
  - Exact before/after syntax examples
- Wait for explicit user approval before making any edits.
- When in doubt about whether a change affects syntax, ask first. Asking too much is always preferable to making an unapproved change that has to be reverted.

## CLI (`rogrid`) Changes

- Any change, addition, or removal to the `rogrid` command/CLI surface—including subcommands, positional arguments, `--flags`/short flags, environment variables, or default behaviors—requires explicit user approval before implementation.
- Never silently invent, alter, extend, deprecate, or remove commands or `--flags`, even for debugging, convenience, or workarounds.
- Whenever a CLI change seems needed, stop and present a proposal first, clearly stating:
  - What is being added, changed, or removed
  - Why it is needed
  - Exact before/after command usage examples
- Wait for explicit user approval before making any edits.
- When in doubt about whether a change affects the `rogrid` CLI, ask first.

## No Hardcoded Limits or Tunables

- Never hardcode values that may need tweaking later—including platform/engine limits (e.g., Roblox/Luau limits like max local variables/registers per file or scope), thresholds, timeouts, batch sizes, or other tunables—inline inside implementation code.
- Define all such limits and defaults in centralized configuration/constants (and expose them as configurable options where appropriate) so updates only require changing one place.
- If a limit or tunable value comes up and it is unclear whether it should be a centralized constant or a user-facing config option, ask the user first.
- Never invent arbitrary caps, rate limits, or silent truncation limits without explicit user approval; only propose bounds when strictly required by platform/engine physics or to prevent unbounded memory growth.

## Architecture Over Hacks

- Never bolt on hacky workarounds, special-case patches, or glue code to force a feature or fix into a design that does not cleanly support it.
- Prefer properly reworking or refactoring the underlying architecture—even when it is a large change—over accumulating unmaintainable code.
- When a feature or fix requires a significant rework, stop and propose the rework to the user first (explaining why the current structure does not fit and what the clean redesign looks like) before implementing it.
- Do not keep dead fallback paths or legacy compatibility shims after a rework unless explicitly requested.

## Compiler Architecture

- Keep the base compiler (`crates/rogrid/src/compiler/stages/`) lean and feature-agnostic.
- Every compiler feature lives in its own isolated folder under `crates/rogrid/src/compiler/features/<name>/`, implements the `Feature` trait (`init`, `extract`, `validate`, `generate`, `collect_schema`), and is registered in `compiler/features/mod.rs`.
- Features must not import from another feature's internals; shared feature-agnostic helpers belong under `crates/rogrid/src/compiler/` (e.g. `layout.rs`, `luau.rs`, `resolve.rs`).
- Keep feature-private constants and diagnostic codes inside `crates/rogrid/src/compiler/features/<name>/` (e.g. `constants.rs`), base compiler diagnostic codes in `crates/rogrid/src/compiler/diagnostics.rs`, and only genuinely cross-subsystem constants in `crates/rogrid/src/constants.rs`.
- Raw Luau ASTs must not leak past the `extract` stage; validation, codegen, and stubs operate on typed IR and emit into `EmitPlan` rather than writing to disk directly.
- All generated Luau (runtime, proxies, boot scripts, and stubs) must be `--!strict` with zero `:: any` casts and stay `O(1)` in root-scope locals (e.g. wrap per-module boot blocks in `do ... end`).

## Studio Plugin, Companion & MCP Architecture

- Studio plugin Luau source lives at top-level `plugin/` (not inside `crates/`), must be `--!strict` with zero `:: any` casts, and keeps `plugin/ui/` decoupled from networking and Studio lifecycle (`transport.luau`, `session.luau`, `modes/`).
- Keep Rust CLI constants (`crates/rogrid/src/constants.rs`) and Studio plugin config (`plugin/config.luau`) separate; verify shared wire values (port, protocol version, WS path, attribute names) stay in sync via tests rather than merging or codegenning them.
- Companion/dev metadata, raw server remote error forwarding (`EXPOSE_SERVER_ERRORS`), and inspector hooks must only emit in `EmitMode::Dev` (never `rogrid build` / `EmitMode::Release`) and stay inactive outside Studio (`RunService:IsStudio()`).
- `crates/rogrid/src/plugin/`, `companion/`, `mcp/`, and `sync/` must not import from `compiler/features/*` internals; read compiler metadata through `CompileOutput` / `ProjectSchema` (`Feature::collect_schema`).
- The local Companion server binds strictly to `127.0.0.1` and validates `Host` and browser `Origin`.
- `rogrid mcp` supports MCP `2026-07-28` (`server/discover`, `resultType`) alongside `initialize` fallback (`2024-11-05` through `2025-11-25`), sends concise server `instructions`, marks every tool read-only (`readOnlyHint: true`, `openWorldHint: false`), and returns concise plain text (`content` text only, no `structuredContent` or `outputSchema`).

## Documentation

- Documentation lives as plain Markdown in `docs/` and is built by Astro Starlight in `site/` (deployed via Cloudflare Workers `cf` / `cloudflare.config.ts`). Keep `docs/` free of site/theme code and `site/` free of doc content.
- Keep docs in sync with code: any change to CLI flags, `rogrid.toml`, syntax, public Luau APIs, or diagnostic codes must update the corresponding pages in `docs/`.
- Match the established Laravel-style voice: warm, concise, plain Roblox developer terms, simplest realistic examples (no `--!strict` headers, no top-level startup anti-patterns, no compiler/internals jargon outside `reference/diagnostics.md`), and no em-dashes (`—`) or en-dashes (`–`).
- Verify every example against the real `rogrid` binary / `luau-lsp` (new solver), and run `pnpm --dir site build` when editing `docs/` or `site/`.

## Testing & Versioning

- Keep `crates/rogrid` integration tests consolidated under `crates/rogrid/tests/integration/` (`main.rs` + module files) rather than adding new top-level `tests/*.rs` binaries, so `cargo test` stays fast to link.
- Keep the CLI/package version in one place (`[workspace.package]` in `Cargo.toml`); `rogrid --version` reads it via clap and must never hardcode a second copy.

## Pre-1.0 Policy (Temporary — remove at v1.0)

- RoGrid is currently pre-1.0 and has no external users yet; full public launch will be v1.0.
- Breaking changes are completely fine (once approved under the rules above). Do not preserve backwards compatibility, deprecation warnings, migration shims, or legacy code paths—just replace them cleanly.
