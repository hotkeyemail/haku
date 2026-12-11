import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import ContextMenuPage from "../../../content/design/components/context-menu.mdx";

export const Route = createFileRoute("/design/components/context-menu")({
  component: ContextMenuRoute,
});

function ContextMenuRoute() {
  return <ContextMenuPage components={mdxComponents} />;
}
