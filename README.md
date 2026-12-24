# RoGrid v3

> **Work in progress** — This repository is an active, pre-1.0 rewrite of [RoGrid v1](https://github.com/RoGrid-HQ/rogrid). APIs, CLI commands, and internals are still evolving and not yet ready for production use.

RoGrid is a strict-Luau framework and compiler for Roblox games. Write normal Luau modules while the `rogrid` CLI compiles the client/server boundary (`@rogrid/net`, `@rogrid/state`), runtime validation, realm/multi-place isolation, editor type stubs, and the Studio Companion plugin.

## Experimental Luau Syntax

Unshipped beta Luau syntax (`export const` / `export local` / `export function` from Luau Modularity, and `if local` / `while local`) is disabled by default so compiled output always runs cleanly in live Roblox experiences, Lune, and default `luau-lsp`.

All compiler AST and analyzer plumbing for `export` value declarations is kept in place — once Roblox ships Luau Modularity natively, toggling `LuauExportValueSyntax` to `true` in [crates/rogrid-luau/src/constants.rs](crates/rogrid-luau/src/constants.rs) re-enables it immediately.
