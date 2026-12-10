import { cn } from "cn";
import { Text } from "@haku/ui/components/text";
import { useCopy } from "@haku/ui/hooks/use-copy";

import { valueOf, variableOf } from "./theme-values";

/** One theme token: its name, the utility that draws it, and what it is for. */
export interface ColorToken {
  name: string;
  swatch: string;
  meaning: string;
}

/** Tokens that play one role, shown together. */
export interface ColorGroup {
  title: string;
  use: string;
  tokens: ColorToken[];
}

/** Every colour token in the theme, grouped by role. */
export const colorGroups: ColorGroup[] = [
  {
    title: "Surfaces",
    use: "The page and what is raised above it, each with the colour of its text.",
    tokens: [
      { name: "background", swatch: "bg-background", meaning: "The page." },
      { name: "foreground", swatch: "bg-foreground", meaning: "The default text." },
      { name: "card", swatch: "bg-card", meaning: "Raised surfaces: panels." },
      { name: "card-foreground", swatch: "bg-card-foreground", meaning: "Text on a card." },
      { name: "popover", swatch: "bg-popover", meaning: "Raised surfaces: menus and dialogs." },
      {
        name: "popover-foreground",
        swatch: "bg-popover-foreground",
        meaning: "Text on a popover.",
      },
    ],
  },
  {
    title: "Actions and fills",
    use: "The one solid action, and the quiet fills for hover, selection and low emphasis.",
    tokens: [
      {
        name: "primary",
        swatch: "bg-primary",
        meaning: "The one solid action, and the strongest text.",
      },
      {
        name: "primary-foreground",
        swatch: "bg-primary-foreground",
        meaning: "Text on a primary fill.",
      },
      {
        name: "secondary",
        swatch: "bg-secondary",
        meaning: "A quiet fill for hover and selection.",
      },
      {
        name: "secondary-foreground",
        swatch: "bg-secondary-foreground",
        meaning: "Text on a secondary fill.",
      },
      { name: "muted", swatch: "bg-muted", meaning: "A quiet fill for low-emphasis areas." },
      { name: "muted-foreground", swatch: "bg-muted-foreground", meaning: "Secondary text." },
      { name: "accent", swatch: "bg-accent", meaning: "A fill for hover and selection." },
      {
        name: "accent-foreground",
        swatch: "bg-accent-foreground",
        meaning: "Text on an accent fill.",
      },
    ],
  },
  {
    title: "State",
    use: "Colour that carries a meaning. Always pair it with a word or a mark.",
    tokens: [
      { name: "destructive", swatch: "bg-destructive", meaning: "Error and irreversible actions." },
      { name: "success", swatch: "bg-success", meaning: "State: success." },
      { name: "warning", swatch: "bg-warning", meaning: "State: warning." },
      { name: "info", swatch: "bg-info", meaning: "State: information." },
    ],
  },
  {
    title: "Borders and focus",
    use: "Borders separate things, since there are no shadows.",
    tokens: [
      { name: "border", swatch: "bg-border", meaning: "Dividers and panel edges." },
      { name: "input", swatch: "bg-input", meaning: "Control borders." },
      { name: "ring", swatch: "bg-ring", meaning: "The focus ring." },
    ],
  },
  {
    title: "Charts",
    use: "Chart series, from strongest to weakest.",
    tokens: [
      { name: "chart-1", swatch: "bg-chart-1", meaning: "Chart series, strongest." },
      { name: "chart-2", swatch: "bg-chart-2", meaning: "Chart series." },
      { name: "chart-3", swatch: "bg-chart-3", meaning: "Chart series." },
      { name: "chart-4", swatch: "bg-chart-4", meaning: "Chart series." },
      { name: "chart-5", swatch: "bg-chart-5", meaning: "Chart series, weakest." },
    ],
  },
  {
    title: "Sidebar",
    use: "The console shell has its own background, text, accent, border and ring.",
    tokens: [
      { name: "sidebar", swatch: "bg-sidebar", meaning: "The console sidebar." },
      { name: "sidebar-foreground", swatch: "bg-sidebar-foreground", meaning: "Sidebar text." },
      {
        name: "sidebar-primary",
        swatch: "bg-sidebar-primary",
        meaning: "The sidebar's solid action.",
      },
      {
        name: "sidebar-primary-foreground",
        swatch: "bg-sidebar-primary-foreground",
        meaning: "Text on the sidebar's solid action.",
      },
      {
        name: "sidebar-accent",
        swatch: "bg-sidebar-accent",
        meaning: "Sidebar hover and selection.",
      },
      {
        name: "sidebar-accent-foreground",
        swatch: "bg-sidebar-accent-foreground",
        meaning: "Text on a sidebar hover or selection.",
      },
      { name: "sidebar-border", swatch: "bg-sidebar-border", meaning: "Sidebar dividers." },
      { name: "sidebar-ring", swatch: "bg-sidebar-ring", meaning: "The sidebar's focus ring." },
    ],
  },
  {
    title: "Dither",
    use: "The ink, paper and series colours of the dithered components.",
    tokens: [
      { name: "dither-ink", swatch: "bg-dither-ink", meaning: "Ink of dithered components." },
      { name: "dither-paper", swatch: "bg-dither-paper", meaning: "Paper of dithered components." },
      { name: "dither-blue", swatch: "bg-dither-blue", meaning: "Dither series: blue." },
      { name: "dither-purple", swatch: "bg-dither-purple", meaning: "Dither series: purple." },
      { name: "dither-green", swatch: "bg-dither-green", meaning: "Dither series: green." },
      { name: "dither-pink", swatch: "bg-dither-pink", meaning: "Dither series: pink." },
      { name: "dither-orange", swatch: "bg-dither-orange", meaning: "Dither series: orange." },
      { name: "dither-red", swatch: "bg-dither-red", meaning: "Dither series: red." },
      { name: "dither-grey", swatch: "bg-dither-grey", meaning: "Dither series: grey." },
    ],
  },
];

/** The order a token's two themes are shown in. */
const themes = ["dark", "light"] as const;

/** One section per role, each a grid of swatches. */
export function ColorTokens() {
  return colorGroups.map((group) => <Group key={group.title} group={group} />);
}

function Group({ group }: { group: ColorGroup }) {
  const id = `colors-${group.title.toLowerCase().replaceAll(" ", "-")}`;
  return (
    <section aria-labelledby={id} className="flex flex-col gap-3">
      <Text variant="heading" level={2} size="lg" id={id}>
        {group.title}
      </Text>
      <Text variant="muted">{group.use}</Text>
      <ul className="grid grid-cols-2 gap-x-3 gap-y-6 pt-1 lg:grid-cols-4">
        {group.tokens.map((token) => (
          <Token key={token.name} token={token} />
        ))}
      </ul>
    </section>
  );
}

/**
 * One token: a swatch in each theme, dark on the left, that copies the CSS variable, and the name,
 * use and values under it. The halves sit under the `dark` and `light` classes, so each shows its
 * own theme on any page. Those two are theme classes, not utilities.
 */
function Token({ token }: { token: ColorToken }) {
  const { copied, copy } = useCopy();
  const variable = `var(--${variableOf(token.name)})`;
  return (
    <li className="flex min-w-0 flex-col gap-2" data-token={token.name}>
      <button
        type="button"
        aria-label={`Copy ${variable}`}
        onClick={() => void copy(variable)}
        className="flex h-16 w-full cursor-pointer border border-input focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring focus-visible:outline-solid"
      >
        {themes.map((theme) => (
          <span key={theme} aria-hidden="true" className={cn("flex-1", theme, token.swatch)} />
        ))}
      </button>
      <div className="flex flex-col gap-1">
        <Text size="xs" className="font-bold break-words">
          {token.name}
        </Text>
        <Text variant="caption" aria-live="polite">
          {copied ? "Copied" : token.meaning}
        </Text>
      </div>
      <dl className="grid gap-x-2 cols-auto-fill">
        {themes.map((theme) => (
          <div key={theme} className="contents">
            <Text variant="caption" render={<dt />}>
              {theme === "dark" ? "Dark" : "Light"}
            </Text>
            <Text size="xs" render={<dd />} className="min-w-0 break-words">
              {valueOf(token.name, theme)}
            </Text>
          </div>
        ))}
      </dl>
    </li>
  );
}
