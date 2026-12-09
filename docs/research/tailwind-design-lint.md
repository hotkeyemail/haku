# Linting a closed Tailwind design system with oxlint

> Point-in-time evidence, not a decision. What Haku decided is in the [ADRs](../adr/), the [architecture](../architecture.md) and the [stack](../stack.md); what is still open is in the [issue tracker](../agents/issue-tracker.md#deferred-work-and-milestones).

Research date: 2026-12-09. Question: can `packages/ui` forbid off-scale Tailwind classes (numeric spacing such as `p-7`, arbitrary values such as `p-[13px]`, unregistered classes) with oxlint, and how does Tailwind 4 let the theme itself be closed to named steps. Versions in the repo: `oxlint` 1.96.0, `oxlint-tsgolint` 7.0.2009, `tailwindcss` and `@tailwindcss/vite` 4.3.5 (`packages/ui/package.json`). No `.oxlintrc.json` or `oxlint.config.*` exists yet; `packages/ui` runs `oxlint --type-aware src preview-app` with defaults.

## Summary

- **oxlint can run ESLint plugins** through `jsPlugins`. Status: **alpha**, "not subject to semver" (promoted to alpha in 1.55.0, 2026-03-12). 1.96.0 is past that; latest is 1.97.0 (2026-12-07).
- **`eslint-plugin-better-tailwindcss` 4.12.0** (2026-12-08) supports Tailwind 4 with a CSS entry file (`entryPoint`), lists `oxlint ^1.35.0` as an optional peer, and names Oxlint as a supported host. **Verified here** with oxlint 1.96.0 + plugin 4.12.0 + tailwindcss 4.3.5 in a scratch project: it loads, reads an `@theme` entry file and reports.
- The rule is **`no-unknown-classes`** (not `no-unregistered-classes`; that name does not exist in the current docs). `no-restricted-classes` takes regex bans with a per-pattern `message`. There is no dedicated "no arbitrary values" rule: ban them with a `no-restricted-classes` regex, as the rule's own docs show.
- **Closing the theme is better done in CSS than in lint.** `--spacing-*: initial` (or `--spacing: initial`) removes the numeric scale: `p-7`, `gap-3`, `w-17` stop generating (verified by compiling). Arbitrary values (`p-[13px]`) and the literal utilities (`p-px`, `w-1/2`, `h-screen`, `rounded-full`) still generate, so a lint rule is still needed for arbitrary values.
- Known oxlint issues: JS plugins alpha, a monorepo `tailwindcss` resolution issue (needs `cwd`), and one open performance report (about +35s on about 2,000 files in WSL; not seen on a 1-file scratch run, 0.7s).
- Fallbacks if it ever breaks: the theme reset alone (no lint), oxlint's native `no-restricted-syntax`-style rules are not enough for class strings, a small custom JS plugin, or a plain script over the compiled CSS. See "Alternatives".

## 1. oxlint `jsPlugins`

| Claim | Source |
| --- | --- |
| JS plugins are "currently in alpha, and remain under active development". Oxlint's plugin API is compatible with ESLint v9+. | <https://oxc.rs/docs/guide/usage/linter/js-plugins.html> |
| Promoted to alpha in oxlint 1.55.0 (2026-03-12), commit `f339f10` "Promote JS plugins to alpha status (#20281)". | <https://github.com/oxc-project/oxc/blob/main/npm/oxlint/CHANGELOG.md> |
| The config schema in the installed 1.96.0 says "JS plugins are in alpha and not subject to semver". | `node_modules/oxlint/configuration_schema.json`, `jsPlugins` |
| Latest oxlint release at research date: `oxlint_v1.97.0`, 2026-12-07. | <https://github.com/oxc-project/oxc/releases> |

Config syntax (`.oxlintrc.json`; the same keys exist in `oxlint.config.ts` via `defineConfig` from `oxlint`, per the schema description in 1.96.0):

```json
{
  "jsPlugins": ["eslint-plugin-whatever", "./local-plugin.js"],
  "rules": { "whatever/rule1": "error" }
}
```

Aliasing, for a name that clashes with a native plugin: `{ "name": "jsdoc-js", "specifier": "eslint-plugin-jsdoc" }`. Paths resolve relative to the config file. Plugin settings go under the top-level `settings` key ("settings for JS custom plugins loaded via `jsPlugins`", schema). Source for all of the above: <https://oxc.rs/docs/guide/usage/linter/js-plugins.html>.

Supported: "almost all" of the ESLint API (traversal, fixes, options, selectors, `SourceCode`/tokens, scope analysis, code paths, inline disables, language server). Limitations stated by the docs:

- Custom file formats and parsers (Svelte, Vue, Angular) are not supported yet.
- Rules that need TypeScript type information are not supported.
- APIs removed in ESLint v9 or earlier will not be implemented.
- Full API coverage is a goal "over the coming months".
- TypeScript plugin files need Node.js 22.18+ (or Bun/Deno) (schema, `jsPlugins`). The plugins used below are plain JS, so this does not apply.

Earlier gaps cited by the plugin author (2026-02): no editor diagnostics from JS plugins and no JS-file config. Both had upstream PRs (oxc #17840, #17563); the current docs list language-server support and the schema shows `oxlint.config.ts`, so both appear resolved, but the check was not run in an editor here.

## 2. `eslint-plugin-better-tailwindcss`

Version 4.12.0, 2026-12-08 (<https://github.com/schoero/eslint-plugin-better-tailwindcss/releases>). Its `package.json` peers: `eslint ^7 || ^8 || ^9 || ^10`, `oxlint ^1.35.0` (optional), `tailwindcss ^3.3.0 || ^4.1.17` (<https://github.com/schoero/eslint-plugin-better-tailwindcss/blob/main/package.json>). The README calls it an "ESLint/Oxlint plugin" and lists per-rule `tw3`/`tw4` support (<https://github.com/schoero/eslint-plugin-better-tailwindcss>).

### Tailwind 4 and the CSS entry file

The `entryPoint` setting is "the path to the entry file of the css based tailwind config (eg: `src/global.css`)", relative to the `cwd` setting; `tailwindConfig` is for v3 JS configs ("For Tailwind CSS v4 and the css based config, use the `entryPoint` option instead"). Source: <https://github.com/schoero/eslint-plugin-better-tailwindcss/blob/main/docs/settings/settings.md>. It is also accepted per rule. Custom `@theme` values resolve (an early monorepo bug, issue #342, is closed): <https://github.com/schoero/eslint-plugin-better-tailwindcss/issues/342>. The plugin resolves `tailwindcss` from the entry point's location using Node resolution (maintainer comment on <https://github.com/schoero/eslint-plugin-better-tailwindcss/issues/293>), and `cwd` fixes monorepo root runs.

Default selectors cover `class`/`className` attributes and common callees including `cn`, `cva`, `clsx`, `twMerge`, `tv` (checked in `lib/options/callees/*.js` of the installed package), which are the helpers `packages/ui` uses. Custom selectors can be added without replacing the defaults with `selectors: { extends: [...] }` (<https://github.com/schoero/eslint-plugin-better-tailwindcss/blob/main/docs/settings/settings.md#selectors>).

### Rules

Rule names are prefixed `better-tailwindcss/`.

- **`no-unknown-classes`** (correctness): "Disallow unknown classes ... not defined in your Tailwind CSS config file". Options: `ignore: string[]` (regexes, tested also against the class without variants), `detectComponentClasses: boolean` (default `false`; set `true` to accept `@utility`/component classes defined in CSS), plus the common `selectors`, `entryPoint`, `tailwindConfig`, `tsconfig`. Source: <https://github.com/schoero/eslint-plugin-better-tailwindcss/blob/main/docs/rules/no-unknown-classes.md>.
- **`no-restricted-classes`** (correctness): option `restrict: string[] | { pattern: string, message?: string, fix?: string }[]`, default `[]`. Patterns are regular expressions; `$1`, `$2` can be used in `message` and `fix`. Source: <https://github.com/schoero/eslint-plugin-better-tailwindcss/blob/main/docs/rules/no-restricted-classes.md>. Its docs show banning arbitrary values with `{ restrict: ["\\[([^\\[\\]]*?)\\](?!:)"] }`, and say the rule can "disallow features like arbitrary values (`text-[#fff]`), child variants (`*:`) or the `!important` modifier".
- Arbitrary values: no separate rule; use the `no-restricted-classes` regex above. Tailwind-side arbitrary values are documented at <https://tailwindcss.com/docs/adding-custom-styles#arbitrary-values>. The plugin also ships `enforce-canonical-classes`, `no-conflicting-classes`, `no-deprecated-classes`, `no-duplicate-classes` and others (README rule table).

Patterns match the whole class including variants, so anchor them to allow a variant prefix, as the rule docs do (`^([a-zA-Z0-9:/_-]*:)?...$`).

### Under oxlint (verified)

Scratch project outside the repo: `oxlint@1.96.0`, `eslint-plugin-better-tailwindcss@4.12.0`, `tailwindcss@4.3.5`, entry CSS with `@theme { --spacing-*: initial; --spacing-md: 12px; --radius-*: initial; --radius-md: 4px; }`, source `<div className="p-md p-7 rounded-md rounded-lg foo-bar m-[13px] text-[#fff]" />`.

```json
{
  "jsPlugins": ["eslint-plugin-better-tailwindcss"],
  "settings": { "better-tailwindcss": { "entryPoint": "src/g.css" } },
  "rules": {
    "better-tailwindcss/no-unknown-classes": "error",
    "better-tailwindcss/no-restricted-classes": ["error", {
      "restrict": [
        { "pattern": "\\[[^\\]]*\\]", "message": "Arbitrary value is not allowed; use a theme token." },
        { "pattern": "^(.*:)?(p|m|gap)-[0-9]+$", "message": "Numeric spacing is not allowed." }
      ]
    }]
  }
}
```

Result: `p-7`, `rounded-lg` and `foo-bar` were reported by `no-unknown-classes` (so the closed theme is honoured), `p-md` and `rounded-md` were accepted, and both regex bans fired with their custom messages. Run time on the one-file project was 0.7s. Not tested: `--type-aware` together with JS plugins, the real `packages/ui` tree, editor diagnostics.

### Known issues

| Issue | State | Source |
| --- | --- | --- |
| Slow under oxlint: about 25s to about 60s on about 2,000 files (WSL) | Open | <https://github.com/schoero/eslint-plugin-better-tailwindcss/issues/395> |
| "Tailwind CSS is not installed" in a monorepo with oxlint; fix by setting `cwd` | Open | <https://github.com/schoero/eslint-plugin-better-tailwindcss/issues/374> |
| `ENOENT tailwindcss/package.json` when oxlint runs from the monorepo root | Answered in thread: resolution starts from the `entryPoint` | <https://github.com/schoero/eslint-plugin-better-tailwindcss/issues/293> |
| `enforce-canonical-classes` collapse misbehaving under oxlint | Closed, fixed in Tailwind 4.2.0 | <https://github.com/schoero/eslint-plugin-better-tailwindcss/issues/321> |

None affects the two rules above. The `packages/ui` setup should set `cwd` to the package directory and an `entryPoint` of `src/styles/globals.css`, since `bun` hoists `tailwindcss` to the repo root `node_modules`.

## 3. Tailwind 4: closing theme namespaces

Sources: <https://tailwindcss.com/docs/theme> for the syntax and namespace table; behaviour below was **verified** by compiling with the repo's `tailwindcss@4.3.5` (`compile()` with the default `theme.css` and `utilities.css`, plus the `@theme` block under test) and checking which classes were emitted.

Syntax from the docs: "To completely override an entire namespace in the default theme, set the entire namespace to `initial` using the special asterisk syntax" (`--color-*: initial;`), after which "all of the default utilities that use that namespace ... will be removed, and only your custom values ... will be available". `--*: initial;` removes the whole default theme. The namespace table lists `--spacing-*`, `--radius-*`, `--shadow-*`, `--inset-shadow-*`, `--drop-shadow-*`, `--text-*`, `--font-weight-*`, `--tracking-*`, `--leading-*`, `--blur-*`, `--breakpoint-*`, `--container-*`, `--ease-*`, `--animate-*` and others.

```css
@theme {
  --spacing-*: initial;      /* or `--spacing: initial;` */
  --spacing-xs: 4px;
  --spacing-md: 12px;

  --radius-*: initial;
  --radius-md: 4px;

  --shadow-*: initial;
  --shadow-card: 0 1px 0 rgb(0 0 0 / 0.2);

  --text-*: initial;
  --text-body: 14px;
}
```

Spacing: the docs page does not describe the multiplier. The default theme sets a single `--spacing: 0.25rem` and numeric utilities such as `p-7` are computed from it (the docs show `--spacing: 4px` in a custom theme and `--spacing()` in `@utility`: <https://tailwindcss.com/docs/adding-custom-styles>). Verified results (candidate classes, generated or not):

| Theme | `p-7` | `gap-3` | `w-17` | `p-md` | `p-px` | `w-1/2` | `h-screen` | `p-[13px]` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| default | yes | yes | yes | no | yes | yes | yes | yes |
| `--spacing: initial` + `--spacing-md` | no | no | no | yes | yes | yes | yes | yes |
| `--spacing-*: initial` + `--spacing-md` | no | no | no | yes | yes | yes | yes | yes |

So after resetting, numeric steps stop generating, and only named steps (`p-md`) and the literal utilities remain. `--spacing-*: initial` and `--spacing: initial` behaved identically in 4.3.5; the namespace form is the one the docs document. Radius, shadow and text resets also worked: with `--radius-*`, `--shadow-*`, `--text-*` reset and one step each defined, `rounded-lg`, `rounded-sm`, `shadow-md`, `text-lg`, `text-sm` stopped generating while `rounded-md`, `shadow-card` and `text-body` generated. `rounded-full` (a literal) still generates.

What a theme reset does not remove: arbitrary values (`p-[13px]`, `text-[#fff]`, `p-(--var)`), fractions and keywords that are not theme values (`w-1/2`, `h-screen`, `p-px`), and arbitrary properties (`[mask-type:luminance]`). Those need the `no-restricted-classes` bans, which matters because an unknown class in the plugin is judged against the theme, but an arbitrary value is a valid class. A name collision to watch: `--spacing-*` and `--container-*` both feed `max-w-*`.

Note for `packages/ui`: `globals.css` uses `@theme inline` with `--radius-sm..4xl` derived from `--radius`, and imports `tw-animate-css` and `shadcn/tailwind.css`, which add their own utilities. Resetting a namespace must come before the steps that should survive, and the shadcn components copied into the repo use numeric classes (`p-4`, `gap-2`, `rounded-lg`) that would stop working. Not checked here.

## 4. Alternatives if the plugin fails under oxlint

1. **Theme reset only.** Section 3 already makes off-scale numeric classes inert in the CSS build; an unregistered class simply produces no CSS. Cost: no failure at lint time and arbitrary values stay possible.
2. **Run the same plugin under ESLint** for the one rule set only (the plugin's primary host, ESLint 7 to 10 per its peers), keeping oxlint for everything else. Cost: a second linter in the repo.
3. **A small local JS plugin for oxlint** (`jsPlugins: ["./lint/design.js"]`), with one rule that walks `className`/`cn`/`cva` string literals and tests regexes. The ESLint-compatible plugin API is the documented extension point (<https://oxc.rs/docs/guide/usage/linter/js-plugins.html>). It cannot know which classes are registered unless it reads the theme itself.
4. **Native oxlint rules**: `no-restricted-syntax`-style selectors could match string literals in JSX, but they carry no Tailwind awareness and cannot parse `cn(...)`/`cva(...)` structure well. Whether oxlint implements a rule of that name was not checked.
5. **A script over the compiled CSS or source** (grep for `\[[^\]]+\]` in class strings, run in `lefthook`/CI). Crude, but independent of oxlint's alpha status.
6. **Tailwind IntelliSense** `invalidApply`/`unknownClass`-style editor diagnostics are editor-only, so not a CI gate. Not verified against its docs here.

## Recommended setup

1. In `packages/ui/src/styles/globals.css`, reset `--spacing-*`, `--radius-*`, `--shadow-*`, `--text-*` (and any other scale that should be closed) inside `@theme`, then define only the named steps. Fix the existing shadcn components that rely on numeric classes first.
2. Add `eslint-plugin-better-tailwindcss` (pin an exact version, as the repo does) as a dev dependency of `packages/ui`.
3. Add `packages/ui/.oxlintrc.json` with `jsPlugins`, `settings["better-tailwindcss"] = { entryPoint: "src/styles/globals.css", cwd: <package dir> }`, `no-unknown-classes: error` with `detectComponentClasses: true` if `@utility` classes are used, and `no-restricted-classes` with an arbitrary-value regex (`\\[[^\\]]*\\]`) and a message pointing to the tokens. Keep `"lint": "oxlint --type-aware src preview-app"`.
4. Treat the JS-plugin layer as alpha: pin the oxlint and plugin versions together, and re-run the lint on a clean checkout after each bump. Measure the run time on the real tree before making it a pre-commit step (issue #395).
5. If it breaks, fall back to option 1 (theme reset only) while the plugin or oxlint is fixed, then option 3.
