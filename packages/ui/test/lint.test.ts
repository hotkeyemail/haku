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

function isDiagnostic(value: unknown): value is Diagnostic {
  return (
    typeof value === "object" &&
    value !== null &&
    "code" in value &&
    typeof value.code === "string" &&
    "message" in value &&
    typeof value.message === "string"
  );
}

function lint(file: string): Diagnostic[] {
  const run = spawnSync(
    join(root, "../../node_modules/.bin/oxlint"),
    ["--config", ".oxlintrc.json", "--format", "json", join("test", "lint-fixtures", file)],
    { cwd: root, encoding: "utf8" },
  );
  if (run.error) throw new Error(`oxlint did not run: ${run.error.message}`);
  let report: unknown;
  try {
    report = JSON.parse(run.stdout);
  } catch {
    throw new Error(`oxlint printed no JSON (exit ${run.status}): ${run.stderr || run.stdout}`);
  }
  if (
    typeof report !== "object" ||
    report === null ||
    !("diagnostics" in report) ||
    !Array.isArray(report.diagnostics) ||
    !report.diagnostics.every(isDiagnostic)
  ) {
    throw new Error(`Unexpected oxlint report: ${run.stdout}`);
  }
  return report.diagnostics;
}

const restricted = "better-tailwindcss(no-restricted-classes)";
const scoped = "scoped-classes(no-restricted-classes)";

/** Every message in `messages` must appear among the diagnostics, each from the named rule. */
const cases: { name: string; code: string; messages: string[] }[] = [
  { name: "arbitrary-value", code: restricted, messages: ["arbitrary"] },
  { name: "palette-colour", code: restricted, messages: ["palette"] },
  { name: "rounded", code: restricted, messages: ["rounded"] },
  { name: "shadow", code: restricted, messages: ["shadows"] },
  { name: "text-class", code: scoped, messages: ["<Text>"] },
  { name: "fg-colour", code: scoped, messages: ["fg-*"] },
  { name: "spacing", code: restricted, messages: ["spacing"] },
  { name: "sizing", code: restricted, messages: ["integer steps"] },
  // The important modifier, leading or trailing, must not hide a banned class.
  { name: "important", code: restricted, messages: ["spacing", "palette", "rounded", "shadows"] },
  { name: "unknown-class", code: "better-tailwindcss(no-unknown-classes)", messages: ["flurb-9"] },
  { name: "icon-button", code: "jsx-a11y(control-has-associated-label)", messages: [""] },
];

describe("design lint", () => {
  it("has a wrong and a right fixture for every case", () => {
    const files = readdirSync(fixtures).sort();
    expect(files).toEqual(
      cases.flatMap((c) => [`${c.name}.right.tsx`, `${c.name}.wrong.tsx`]).sort(),
    );
  });

  describe.each(cases)("$name", ({ name, code, messages }) => {
    it("fails the wrong file with the expected rule", () => {
      const diagnostics = lint(`${name}.wrong.tsx`);
      expect(diagnostics.length).toBeGreaterThan(0);
      // A reset theme can also make the class unknown, so look for the expected rule among them.
      for (const message of messages) {
        expect(diagnostics.some((d) => d.code === code && d.message.includes(message))).toBe(true);
      }
    });

    it("passes the right file", () => {
      expect(lint(`${name}.right.tsx`)).toEqual([]);
    });
  });
});
