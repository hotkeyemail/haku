import { Link, createFileRoute } from "@tanstack/react-router";
import { buttonVariants } from "@haku/ui/components/button";
import { Text } from "@haku/ui/components/text";

import { AsciiBackground } from "../site/ascii-background";

export const Route = createFileRoute("/")({
  component: Home,
});

/**
 * One callout, centred in the viewport, and the links at the bottom. The links row is as tall as
 * the header above, so the space between them centres on the viewport, not just on `main`.
 * `isolate` keeps the background behind the content and in front of the page.
 */
function Home() {
  return (
    <main className="relative isolate flex min-h-under-header flex-col items-center">
      <AsciiBackground />
      <div className="flex flex-1 flex-col items-center justify-center gap-4 px-4 text-center">
        <Text variant="heading" level={1} size="xl" className="max-w-xl text-balance">
          Email infrastructure, without the infrastructure.
        </Text>
        <Text variant="muted" className="text-balance">
          Open source. Isolated by design. On demand.
        </Text>
      </div>
      <nav aria-label="Haku links" className="flex h-14 items-center justify-center gap-6">
        <a
          className={buttonVariants({ variant: "link" })}
          href="https://github.com/hotkeyemail/haku"
        >
          GitHub
        </a>
        <Link className={buttonVariants({ variant: "link" })} to="/design">
          Design guidelines
        </Link>
      </nav>
    </main>
  );
}
