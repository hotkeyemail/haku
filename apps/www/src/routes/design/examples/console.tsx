import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import ConsolePage from "../../../content/design/examples/console.mdx";

export const Route = createFileRoute("/design/examples/console")({
  component: ConsoleRoute,
});

function ConsoleRoute() {
  return <ConsolePage components={mdxComponents} />;
}
