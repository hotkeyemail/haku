// @vitest-environment node
import { spawnSync } from "node:child_process";
import { readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/**
 * Runs oxlint with the package's real config over one wrong and one right file per design rule.
 * The fixtures live outside the paths `bun run lint` checks.
 */
const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const fixtures = join(root, "test", "lint-fixtures");

interface Diagnostic {
  code: string;
  message: string;
}

function lint(file: string): Diagnostic[] {
  const run = spawnSync(
    join(root, "../../node_modules/.bin/oxlint"),
    ["--config", ".oxlintrc.json", "--format", "json", join("test", "lint-fixtures", file)],
    { cwd: root, encoding: "utf8" },
  );
  const report = JSON.parse(run.stdout) as { diagnostics: Diagnostic[] };
  return report.diagnostics;
}

const cases: { name: string; code: string; message: string }[] = [
  {
    name: "arbitrary-value",
    code: "better-tailwindcss(no-restricted-classes)",
    message: "arbitrary",
  },
  { name: "palette-colour", code: "better-tailwindcss(no-restricted-classes)", message: "palette" },
  { name: "rounded", code: "better-tailwindcss(no-restricted-classes)", message: "rounded" },
  { name: "shadow", code: "better-tailwindcss(no-restricted-classes)", message: "shadows" },
  { name: "text-class", code: "better-tailwindcss(no-restricted-classes)", message: "<Text>" },
  { name: "spacing", code: "better-tailwindcss(no-restricted-classes)", message: "spacing" },
  { name: "unknown-class", code: "better-tailwindcss(no-unknown-classes)", message: "flurb-9" },
  { name: "icon-button", code: "jsx-a11y(control-has-associated-label)", message: "" },
];

describe("design lint", () => {
  it("has a wrong and a right fixture for every case", () => {
    const files = readdirSync(fixtures).sort();
    expect(files).toEqual(
      cases.flatMap((c) => [`${c.name}.right.tsx`, `${c.name}.wrong.tsx`]).sort(),
    );
  });

  describe.each(cases)("$name", ({ name, code, message }) => {
    it("fails the wrong file with the expected rule", () => {
      const diagnostics = lint(`${name}.wrong.tsx`);
      expect(diagnostics.length).toBeGreaterThan(0);
      // A reset theme can also make the class unknown, so look for the expected rule among them.
      expect(diagnostics.some((d) => d.code === code && d.message.includes(message))).toBe(true);
    });

    it("passes the right file", () => {
      expect(lint(`${name}.right.tsx`)).toEqual([]);
    });
  });
});
