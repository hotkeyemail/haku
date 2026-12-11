import { resolve } from "node:path";

import mdx from "@mdx-js/rollup";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  resolve: {
    alias: [
      {
        find: /^@haku\/ui\/((?:components|lib|hooks)\/.*)$/,
        replacement: resolve(import.meta.dirname, "../../packages/ui/src/$1"),
      },
    ],
  },
  plugins: [mdx(), react()],
  test: {
    environment: "jsdom",
    include: ["test/**/*.test.{ts,tsx}"],
    // The colors page reads the theme's values from its stylesheet, which tests would otherwise stub.
    css: { include: [/globals\.css/] },
  },
});
