import { fileURLToPath } from "node:url";
import mdx from "@mdx-js/rollup";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [mdx(), react()],
  resolve: {
    // As packages/ui's own tests do: the library's files import one another by package name, and
    // some of those names (such as `@haku/ui/lib/dither/fill`) are not in its export map.
    alias: { "@haku/ui": fileURLToPath(new URL("../../packages/ui/src", import.meta.url)) },
  },
  test: {
    environment: "jsdom",
    include: ["test/**/*.test.{ts,tsx}"],
  },
});
