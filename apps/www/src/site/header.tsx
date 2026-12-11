import { RiMoonLine, RiSunLine } from "@remixicon/react";
import { Link } from "@tanstack/react-router";
import { Button } from "@haku/ui/components/button";
import { Logo } from "@haku/ui/components/logo";
import { Text } from "@haku/ui/components/text";

import { LogoMenu } from "./logo-menu";
import { useTheme } from "./theme";
import { useInDesign } from "./use-in-design";

/**
 * The site header on every page: the lockup, linking home, and the theme toggle. In the design
 * section the lockup reads DESIGN instead of the wordmark.
 */
export function SiteHeader() {
  const inDesign = useInDesign();
  return (
    <header className="sticky top-0 z-40 flex h-14 items-center justify-between gap-4 border-b border-border bg-background px-4">
      <LogoMenu>
        <Text render={<Link to="/" />} tone="foreground" className="inline-flex items-center gap-2">
          <Logo className="size-6" />
          <Text render={<span />} size="lg" tone="foreground" className="font-bold">
            {inDesign ? "DESIGN" : "HAKU."}
          </Text>
        </Text>
      </LogoMenu>
      <ThemeToggle />
    </header>
  );
}

/** Shows the icon of the theme it switches to, and says so in its name. */
function ThemeToggle() {
  const { theme, toggle } = useTheme();
  const next = theme === "dark" ? "light" : "dark";
  const Icon = theme === "dark" ? RiSunLine : RiMoonLine;
  return (
    <Button
      variant="outline"
      size="icon-sm"
      aria-label={`Switch to ${next} theme`}
      onClick={toggle}
    >
      <Icon />
    </Button>
  );
}
