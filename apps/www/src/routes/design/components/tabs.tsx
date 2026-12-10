import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import TabsPage from "../../../content/design/components/tabs.mdx";

export const Route = createFileRoute("/design/components/tabs")({
  component: TabsRoute,
});

function TabsRoute() {
  return <TabsPage components={mdxComponents} />;
}
