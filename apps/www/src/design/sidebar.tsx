import { Link } from "@tanstack/react-router";
import { Text } from "@haku/ui/components/text";

import { designNav } from "./nav";

/** The grouped navigation of the design section. The current page is marked with aria-current. */
export function DesignSidebar() {
  return (
    <nav
      aria-label="Design guidelines"
      className="flex flex-col gap-6 border-b border-border p-4 md:w-56 md:shrink-0 md:border-r md:border-b-0"
    >
      {designNav.map((group) => (
        <div key={group.title} className="flex flex-col gap-2">
          <Text variant="kicker" level={2}>
            {group.title}
          </Text>
          <ul className="flex flex-col gap-1">
            {group.items.map((item) => (
              <li key={item.to}>
                <Text
                  render={
                    <Link
                      to={item.to}
                      activeOptions={{ exact: true }}
                      activeProps={{ className: "font-bold" }}
                    />
                  }
                  tone="muted"
                  size="sm"
                >
                  {item.title}
                </Text>
              </li>
            ))}
          </ul>
        </div>
      ))}
    </nav>
  );
}
