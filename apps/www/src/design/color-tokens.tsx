import { cn } from "cn";
import { Text } from "@haku/ui/components/text";

/** One theme token: its name, the utility that draws it, and what it is for. */
export interface ColorToken {
  name: string;
  swatch: string;
  meaning: string;
}

/** Every colour token in the theme, in the order of docs/design.md. */
export const colorTokens: ColorToken[] = [
  { name: "background", swatch: "bg-background", meaning: "The page." },
  { name: "foreground", swatch: "bg-foreground", meaning: "The default text." },
  { name: "card", swatch: "bg-card", meaning: "Raised surfaces: panels." },
  { name: "card-foreground", swatch: "bg-card-foreground", meaning: "Text on a card." },
  { name: "popover", swatch: "bg-popover", meaning: "Raised surfaces: menus and dialogs." },
  { name: "popover-foreground", swatch: "bg-popover-foreground", meaning: "Text on a popover." },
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
  { name: "secondary", swatch: "bg-secondary", meaning: "A quiet fill for hover and selection." },
  {
    name: "secondary-foreground",
    swatch: "bg-secondary-foreground",
    meaning: "Text on a secondary fill.",
  },
  {
    name: "muted",
    swatch: "bg-muted",
    meaning: "A quiet fill for low-emphasis areas.",
  },
  { name: "muted-foreground", swatch: "bg-muted-foreground", meaning: "Secondary text." },
  { name: "accent", swatch: "bg-accent", meaning: "A fill for hover and selection." },
  { name: "accent-foreground", swatch: "bg-accent-foreground", meaning: "Text on an accent fill." },
  { name: "destructive", swatch: "bg-destructive", meaning: "Error and irreversible actions." },
  { name: "success", swatch: "bg-success", meaning: "State: success." },
  { name: "warning", swatch: "bg-warning", meaning: "State: warning." },
  { name: "info", swatch: "bg-info", meaning: "State: information." },
  { name: "border", swatch: "bg-border", meaning: "Dividers and panel edges." },
  { name: "input", swatch: "bg-input", meaning: "Control borders." },
  { name: "ring", swatch: "bg-ring", meaning: "The focus ring." },
  { name: "chart-1", swatch: "bg-chart-1", meaning: "Chart series, strongest." },
  { name: "chart-2", swatch: "bg-chart-2", meaning: "Chart series." },
  { name: "chart-3", swatch: "bg-chart-3", meaning: "Chart series." },
  { name: "chart-4", swatch: "bg-chart-4", meaning: "Chart series." },
  { name: "chart-5", swatch: "bg-chart-5", meaning: "Chart series, weakest." },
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
  { name: "dither-ink", swatch: "bg-dither-ink", meaning: "Ink of dithered components." },
  { name: "dither-paper", swatch: "bg-dither-paper", meaning: "Paper of dithered components." },
  { name: "dither-blue", swatch: "bg-dither-blue", meaning: "Dither series: blue." },
  { name: "dither-purple", swatch: "bg-dither-purple", meaning: "Dither series: purple." },
  { name: "dither-green", swatch: "bg-dither-green", meaning: "Dither series: green." },
  { name: "dither-pink", swatch: "bg-dither-pink", meaning: "Dither series: pink." },
  { name: "dither-orange", swatch: "bg-dither-orange", meaning: "Dither series: orange." },
  { name: "dither-red", swatch: "bg-dither-red", meaning: "Dither series: red." },
  { name: "dither-grey", swatch: "bg-dither-grey", meaning: "Dither series: grey." },
];

/**
 * Every token in both themes. The dark swatch sits under the `dark` class and the light one under
 * `light`, so each shows its own values on a dark page. Those two are theme classes, not utilities.
 */
export function ColorTokens() {
  return (
    <table aria-label="Colour tokens" className="w-full text-left">
      <thead>
        <tr className="border-b">
          <th scope="col" className="p-2">
            <Text variant="label">Token</Text>
          </th>
          <th scope="col" className="p-2">
            <Text variant="label">Meaning</Text>
          </th>
          <th scope="col" className="p-2">
            <Text variant="label">Dark</Text>
          </th>
          <th scope="col" className="p-2">
            <Text variant="label">Light (provisional)</Text>
          </th>
        </tr>
      </thead>
      <tbody>
        {colorTokens.map((token) => (
          <tr key={token.name} className="border-b">
            <th scope="row" className="p-2">
              <Text size="sm">{token.name}</Text>
            </th>
            <td className="p-2">
              <Text variant="muted" size="sm">
                {token.meaning}
              </Text>
            </td>
            <td className="p-2">
              <Swatch token={token} theme="dark" />
            </td>
            <td className="p-2">
              <Swatch token={token} theme="light" />
            </td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function Swatch({ token, theme }: { token: ColorToken; theme: "dark" | "light" }) {
  return <span aria-hidden="true" className={cn("block h-6 w-12 border", theme, token.swatch)} />;
}
