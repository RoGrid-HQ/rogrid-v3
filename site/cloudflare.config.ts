import { defineConfig } from "cf/config";

export default defineConfig({
	worker: {
		name: "rogrid-v3-docs",
		compatibilityDate: "2026-12-26",
		domains: ["v3.rogrid.dev"],
		observability: {
			enabled: true,
		},
		assets: {
			htmlHandling: "auto-trailing-slash",
			notFoundHandling: "404-page",
		},
	},
});
