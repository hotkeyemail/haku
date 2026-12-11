import { useEffect, useRef, useState } from "react";
import { Link } from "@tanstack/react-router";
import { cn } from "cn";
import { Collapsible, CollapsibleTrigger } from "@haku/ui/components/collapsible";
import { Text } from "@haku/ui/components/text";

import { designNav } from "./nav";

const pagesId = "design-pages";

/**
 * The grouped navigation of the design section. The current page is marked with aria-current.
 * From md up the pages are always listed beside the content. On a phone they sit behind a
 * disclosure that starts closed and closes again once a page is chosen, so the content comes first.
 * It stays in place under the header and scrolls on its own, while the page scrolls past it. Each
 * page is numbered within its group, and an arrow slides in beside the current one.
 */
export function DesignSidebar() {
  const [open, setOpen] = useState(false);
  const navRef = useRef<HTMLElement>(null);

  // A page opened by its address may sit below the fold of the list, so bring it into view once.
  useEffect(() => {
    const nav = navRef.current;
    const current = nav?.querySelector('[aria-current="page"]');
    if (!nav || !current) return;
    const offset = current.getBoundingClientRect().top - nav.getBoundingClientRect().top;
    if (offset >= nav.clientHeight) nav.scrollTop += offset - nav.clientHeight / 2;
  }, []);

  return (
    <nav
      ref={navRef}
      aria-label="Design guidelines"
      className="sticky top-14 z-30 max-h-under-header overflow-y-auto border-b border-border bg-background md:h-under-header md:w-64 md:shrink-0 md:self-start md:border-r md:border-b-0"
    >
      <Collapsible open={open} onOpenChange={setOpen}>
        <CollapsibleTrigger aria-controls={pagesId} className="w-full px-4 py-4 md:hidden">
          Pages
        </CollapsibleTrigger>
        <div
          id={pagesId}
          className={cn("flex flex-col gap-6 px-4 pb-4 md:pt-4", !open && "max-md:hidden")}
        >
          {designNav.map((group) => (
            <div key={group.title} className="flex flex-col gap-2">
              <Text variant="kicker" level={2}>
                {group.title}
              </Text>
              <ul className="flex flex-col gap-1">
                {group.items.map((item, index) => (
                  <li key={item.to}>
                    <Link
                      to={item.to}
                      activeOptions={{ exact: true }}
                      activeProps={{ className: "font-bold" }}
                      onClick={() => setOpen(false)}
                      className="flex items-baseline gap-2 py-0.5 nav-link"
                    >
                      <Text render={<span />} size="sm" aria-hidden="true" data-arrow="">
                        ›
                      </Text>
                      <Text
                        render={<span />}
                        size="xs"
                        aria-hidden="true"
                        className="tabular-nums"
                        data-number=""
                      >
                        {String(index + 1).padStart(2, "0")}
                      </Text>
                      <Text render={<span />} size="sm">
                        {item.title}
                      </Text>
                    </Link>
                  </li>
                ))}
              </ul>
            </div>
          ))}
        </div>
      </Collapsible>
    </nav>
  );
}
