import type { ReactNode } from "react";
import { Link, useLocation } from "@tanstack/react-router";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuTrigger,
} from "@haku/ui/components/context-menu";
import { useCopy } from "@haku/ui/hooks/use-copy";

import { logoSvg } from "./logo-svg";

/**
 * The foreground of the theme on screen, as the browser resolves it. `body` is `text-foreground`,
 * so its computed colour is the token's value, not the token's name.
 */
function currentForeground() {
  return getComputedStyle(document.body).color;
}

/**
 * Wraps the header lockup in the logo's context menu. "Copy logo as SVG" puts the mark on the
 * clipboard in the current foreground colour. The second item goes to the design guidelines, or
 * home when the reader is already in them.
 */
export function LogoMenu({ children }: { children: ReactNode }) {
  const { copy } = useCopy();
  // Match the path segment, so /designer is not the design section.
  const inDesign = useLocation({
    select: (location) =>
      location.pathname === "/design" || location.pathname.startsWith("/design/"),
  });

  return (
    <ContextMenu>
      <ContextMenuTrigger className="inline-flex">{children}</ContextMenuTrigger>
      <ContextMenuContent>
        <ContextMenuItem onClick={() => void copy(logoSvg(currentForeground()))}>
          Copy logo as SVG
        </ContextMenuItem>
        {inDesign ? (
          <ContextMenuItem render={<Link to="/" />}>Home</ContextMenuItem>
        ) : (
          <ContextMenuItem render={<Link to="/design" />}>Design guidelines</ContextMenuItem>
        )}
      </ContextMenuContent>
    </ContextMenu>
  );
}
