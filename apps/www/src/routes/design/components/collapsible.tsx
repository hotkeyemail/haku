import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import CollapsiblePage from "../../../content/design/components/collapsible.mdx";

export const Route = createFileRoute("/design/components/collapsible")({
  component: CollapsibleRoute,
});

function CollapsibleRoute() {
  return <CollapsiblePage components={mdxComponents} />;
}
