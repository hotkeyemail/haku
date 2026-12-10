import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import SeparatorPage from "../../../content/design/components/separator.mdx";

export const Route = createFileRoute("/design/components/separator")({
  component: SeparatorRoute,
});

function SeparatorRoute() {
  return <SeparatorPage components={mdxComponents} />;
}
