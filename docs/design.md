# haku. / design

How Haku's interfaces look and read. The console comes first; the tokens are meant to serve the website and webmail later. The decisions and the prototypes behind them are on [#58](https://github.com/hotkeyemail/haku/issues/58).

## Feel

Technical, between Render and PlanetScale, closest to OpenStatus. Unkey is the reference for backgrounds.

- Monochrome with cool greys. No accent colour: colour only carries meaning (success, warning, error, info).
- Square corners. Borders, not shadows. One medium density.
- CommitMono is the only typeface.
- Light and dark from day one. Light mode is provisional until its colours and glow get their own pass.
- Sizes run one step above shadcn: the root font size is 112.5%, and buttons are about 40px tall with compact side padding.
- Glow is rare: status dots, a faintly lit panel edge, and the hover of a primary button.

## Words

- Sentence case, no exclamation marks.
- Use [GLOSSARY.md](../GLOSSARY.md) terms.
- Errors say what happened and what to do next.
- Buttons are uppercase.

## Library

`packages/ui` is `@haku/ui`. It follows shadcn's conventions: `components.json` sits in the package, components are added with the shadcn CLI and then restyled in place, and the theme lives in shadcn's CSS variables in `src/styles/globals.css`.

```sh
cd packages/ui
bunx shadcn add <component>   # then restyle it in place
bun run dev                   # component preview
```

Haku adds `--success`, `--warning`, `--info`, `--glow` and `--glow-k` to shadcn's variables.

## Components

| Component | Use |
| --- | --- |
| `Button` | `default` (solid) for the one primary action in a view; `bracket` for secondary actions; `outline` for quieter ones; `destructive` for deletion; `link` for a text link. Don't design with `secondary` or `ghost`: they stay only because generated shadcn components use them. |
| `Card` | Groups one resource or task. |
| `Status` | A resource's state: a square glowing dot and a label. The dot does not pulse. From the Kibo UI registry (`@kibo-ui`). |
| `Badge` | A short label; the base of `Status`. |

## Not yet decided

Open design questions are on the [roadmap](roadmap.md#console-design).
