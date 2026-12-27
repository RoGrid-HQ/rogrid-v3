import { defineConfig } from "cf/config";

export default defineConfig({
	worker: {
		name: "rogrid-docs",
		compatibilityDate: "2026-12-26",
		observability: {
			enabled: true,
		},
		assets: {
			htmlHandling: "auto-trailing-slash",
			notFoundHandling: "404-page",
		},
	},
});
