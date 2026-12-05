/** Drizzle Kit configuration for the control plane's PostgreSQL schema. */

import { defineConfig } from "drizzle-kit";

export default defineConfig({
  dialect: "postgresql",
  schema: "./src/schema.ts",
  out: "./drizzle",
});
