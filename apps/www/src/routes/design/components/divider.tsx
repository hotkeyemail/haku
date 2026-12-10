import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import DividerPage from "../../../content/design/components/divider.mdx";

export const Route = createFileRoute("/design/components/divider")({
  component: DividerRoute,
});

function DividerRoute() {
  return <DividerPage components={mdxComponents} />;
}
