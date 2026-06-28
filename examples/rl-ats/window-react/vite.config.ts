import { resolve } from "node:path";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// Multi-entry lib build: one index.js per task window, each a self-contained
// ESM bundle. @qflow/sdk is external (provided by the host's import map).
export default defineConfig(({ mode }) => {
  const entry = process.env.ENTRY;
  if (!entry) throw new Error("ENTRY env var required (e.g. ENTRY=train)");

  return {
    plugins: [react()],
    define: { "process.env.NODE_ENV": JSON.stringify("production") },
    build: {
      outDir: `dist/${entry}`,
      lib: {
        entry: resolve(__dirname, `src/entries/${entry}.tsx`),
        formats: ["es"],
        fileName: () => "index.js",
      },
      rollupOptions: {
        external: ["@qflow/sdk"],
        output: { inlineDynamicImports: true },
      },
    },
  };
});
