import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import SidebarPage from "../../../content/design/components/sidebar.mdx";

export const Route = createFileRoute("/design/components/sidebar")({
  component: SidebarRoute,
});

function SidebarRoute() {
  return <SidebarPage components={mdxComponents} />;
}
