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
- Headings are uppercase (the `kicker` utility). Everything else, buttons, table heads, tabs and list headers included, is sentence case.

## Library

`packages/ui` is `@haku/ui`. It follows shadcn's conventions: `components.json` sits in the package, components are added with the shadcn CLI and then restyled in place, and the theme lives in shadcn's CSS variables in `src/styles/globals.css`.

```sh
cd packages/ui
bunx shadcn add <component>   # then restyle it in place
bun run dev                   # playground: ?page=components, ?page=blocks or ?page=console
```

Haku adds `--success`, `--warning`, `--info`, `--glow` and `--glow-k` to shadcn's variables.

## Components

| Component | Use |
| --- | --- |
| `Button` | `default` (solid) for the one primary action in a view; `outline` (bracketed) for every secondary action; `destructive` for deletion; `link` for a text link: a dotted underline and a pointer cursor, with no hover effect. There is no `secondary` or `ghost`. |
| `Card` | Groups one resource or task. |
| `Status` | A resource's state: a square glowing dot and a label. The dot does not pulse. Based on the Kibo UI registry (`@kibo-ui`). |
| `Badge` | A short label, 24px tall like `Status`, which is built on it. |
| `Alert` | A notice with a `StatusGlyph` mark by variant: `info`, `success`, `warning`, `destructive`, or `default` (neutral `[·]`). Every alert shows its `StatusGlyph`; there is no custom icon. Add `AlertAction` for a button. |
| `Text` | Every piece of text goes through it: `variant` for the role (body, muted, label, heading, kicker, code, caption, stat), a fixed `size` scale and a `tone`. Other components use `textVariants`, so text classes are not written by hand. |
| `StatusGlyph` | The one set of bracketed state marks, shared by `Toast`, `Alert` and `StatusMark`: `[✓]` success, `[×]` error, `[!]` warning, `[i]` info, `[·]` neutral, and a `Spinner` in brackets for loading. |
| `StatusMark` | A state inline in text or a row: a `StatusGlyph` (`[✓]`, `[×]`, `[i]`, or the spinner while pending) and a word. |
| `Spinner` | Braille spinner for work in progress. Holds still under reduced motion. |
| `PageHeader` | Top of every console page: breadcrumb, title, one-line description, actions on the right. |
| `Sidebar` | The console shell: instance dropdown, search, page links with a `›` caret on the current page and `SidebarMenuBadge` counts, and the signed-in user. |
| `Skeleton`, `ProgressBar`, `Sparkline`, `Divider` | Dithered components from dithercn (`Sparkline` is rebuilt on the `chart` primitive and Recharts: a solid 1px line over a dither-pattern fill, `interactive` adds a quiet tooltip), flat in `components/` like every other one. `ProgressBar` is the only progress bar, at one fixed height (no `size` prop): determinate, segmented, stacked or indeterminate (the same dithered sweep as `Skeleton` across the track). Subtle and monochrome-first; colour them with the semantic tokens, such as `color="var(--success)"`. `Skeleton` replaces shadcn's plain one. dithercn is MIT: derived files carry a header pointing to `packages/ui/THIRD_PARTY_NOTICES.md`. |
| `Ledger` | The default list: text rows on a shared grid, `›` caret and a background on the selected row, no coloured edge, actions shown on hover. Use `Table` only for dense data. |
| `Checklist` | A read-only list of steps: `+` for done (struck through, muted), `-` for to do. No brackets and no hover, so it never reads as an input. For progress, put a `ProgressBar` next to it. |
| `Empty` | Empty states, with `EmptyArt` for ASCII art: `variant` is `mail` (nothing received or no accounts), `search` (no results), `error` (could not load) or `domains` (setup not started). |
| `Checkbox` | The interactive input: ASCII `[ ]` and `[x]`, with `[-]` for a mixed state. Pointer cursor, brackets that brighten on hover and focus. The mark sits in a fixed one-character cell (an invisible placeholder holds it open), so `[ ]` and `[x]` have identical boxes and nothing shifts; there is no hover preview. |
| `Select` | Opens and closes with a short fade and scale; none under reduced motion. |
| `Toast` | Sonner, with the `StatusGlyph` marks `[✓]`, `[×]`, `[!]`, `[i]` and a braille `Spinner` in brackets for `toast.loading` and `toast.promise`. |
| `Switch` | ASCII `[OFF]` / `[ON]`: the state is written out and the on state is filled. |
| `Command` | The ⌘K menu: go to a page or run an action. |
| `CodeBlock` | Source, commands and config the reader copies: syntax colours from the theme, an optional filename in the header and an outline icon button that copies (icon turns into a check). `bare` drops the header for one-line snippets. Based on the Kibo UI registry (`@kibo-ui`), rewritten to use only Shiki. |
| `AlertDialog` | A confirmation that interrupts, for destructive or irreversible actions; it is not dismissed by clicking outside. The action is the `destructive` button, the cancel an outline button. Give `AlertDialogContent` a `confirmText` and add `AlertDialogConfirmField` to make the user type the resource name first: the action stays disabled until it matches exactly, and Enter confirms. Use `Dialog` for everything else. |
| `CopyField` | A read-only mono value with an outline icon button that copies (icon turns into a check, as in `CodeBlock`; both use `useCopy`). `label` names it, `secret` masks the value with `•` until an eye button reveals it, and copying works without revealing. For DNS records, SMTP hosts and keys; do not build ad-hoc copy buttons. |
| `Pagination` | Under a `Ledger` that has more rows than fit. `PaginationSummary` writes "1–25 of 312"; page numbers show the current page in brackets, `[3]`, with `aria-current="page"` in a fixed set of up to seven slots of equal width with tabular figures, so the list never changes width while you page (`paginationRange` returns the numbers and gaps). There is no "Load more"; previous and next are outline buttons. |
| `Combobox` | A searchable select, on Base UI Combobox: type to filter, arrow keys to move, Enter to choose, `ComboboxEmpty` when nothing matches. `›` marks the highlighted option and a check the selected one; the list fades and scales like `Select`. Use `Select` for short lists. It is documented with the form fields. |
| `Steps` | A numbered progression, `01 › 02 › 03`, horizontal or vertical (with descriptions). Done steps show `[✓]`, the current one is filled and has `aria-current="step"`, upcoming ones are muted. It shows progress; it does not navigate. |
| `RadioGroup` | One choice of a few, in ASCII: `( )` and `(•)`, with the same hover, focus and fixed-cell behaviour as `Checkbox` and no hover preview. |
| `SegmentedControl` | Exactly one choice from a few (24h, 7d, 30d), on a Base UI radio group (arrow keys move and choose, `role="radiogroup"`). The chosen option is written in brackets, `[24h]  7d  30d`, the rest muted; brackets are always laid out so nothing shifts. No fill, no borders. In `segmented-control`. There is no toggle group: for several on/off choices use `Checkbox` or `Switch`. |
| `Chart` | The shadcn chart primitive (`chart`, Recharts): `ChartContainer`, `ChartTooltip(Content)`, `ChartLegend(Content)`, restyled to Haku. Square corners, CommitMono 10px muted ticks, hairline dashed grid in `--border`, no rounded bars. Series colours come from `ChartConfig` as `--color-<key>` CSS variables, so they follow the theme. The tooltip matches `Tooltip` (square, `--input` border, `--popover`) with plain rows, a small square swatch, mono values and an optional total (`showTotal`). The legend is sentence-case mono with square swatches. |
| `BarChart` | Mail over time as bars of dither cells (`bar-chart`), built on `Chart`. One series, or several stacked bottom-up in theme tokens (`var(--success)`, `var(--warning)`, `var(--destructive)`). Each series fills with an SVG `<pattern>` of 2px cells (ordered 4x4 tile) coloured by its `--color-<key>` variable, so patterns follow light and dark with no script; each segment has a solid one-cell cap. `fill` picks `gradient` (dense), `dotted`, `hatched` or `solid`. Hover a bar for the tooltip; the Recharts accessibility layer makes the chart focusable with arrow keys, and the figure carries a summary label. Bars grow on mount, never under reduced motion. |
| `Popover` | A small panel next to its trigger for a form or a few controls, such as a list filter. Base UI Popover; opens with the same fade and scale as `Select`, none under reduced motion. Not a menu (use `DropdownMenu`) and not blocking (use `Dialog`). |
| `Collapsible` | Hides detail most people skip, such as advanced settings or raw headers. The trigger leads with the `›` caret, which turns to point down while open (no `[+]`/`[-]`, so it matches the sidebar and ledger). The panel's height eases open; none under reduced motion. |
| `ScrollArea` | Long content in a box of fixed height, with a thin square scrollbar in theme tokens (a border-coloured thumb on a bordered track). The viewport reserves a gutter the width of the scrollbar on an axis that overflows, so content never sits under it. `CodeBlock` uses it, so long lines scroll sideways instead of being clipped. The viewport is a tab stop when it overflows, so arrow keys scroll; give it an `aria-label`. Used around long ledgers and source. |
| `Kbd` | Key hints next to the lists and in menus. |

Keyboard use stays ordinary: ⌘K, arrow keys, Enter and Esc. The console never shows the state of Haku's own services; they stay transparent to the user.

## Blocks

A component is one primitive: a button, a field, a ledger. A block is a piece of product UI composed from components, with a shape of its own: it takes data, not just children, and it would be rebuilt by hand in several places if it were not shared. Blocks live in `src/blocks/`, import from `@haku/ui/blocks/*` (shadcn's `blocks` alias in `components.json`) and are documented on `?page=blocks`. A block may use components and other blocks; a component never imports a block.

| Block | Use |
| --- | --- |
| `StatTile` | A headline figure on an overview, built on `Card`: sentence-case label (or `kicker`), `Text` `stat` value, a signed delta (`+12%`) coloured good or bad (`deltaGood` flips it for bounces), an optional `Sparkline`, small print and `children` (such as a `ProgressBar`). `loading` shows skeletons of the same size. Use it instead of hand-built stat cards. |
| `MessageViewer` | The mail reader, composed from other components: subject, a key/value block of the headers (From, To, Cc, Date, Message-ID), SPF, DKIM and DMARC as `StatusGlyph` marks, a `Collapsible` of raw headers, then `Tabs` for Text, HTML and Raw (in a `ScrollArea` with a `CodeBlock`), and the attachments. HTML mail is untrusted: it renders in an `iframe` with `sandbox=""` (no scripts, forms, popups or same-origin) and a Content-Security-Policy that blocks every request except `data:` images, so tracking pixels never load. |

## Not yet decided

Open design questions are on the [roadmap](roadmap.md#console-design).
