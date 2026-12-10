import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import TooltipPage from "../../../content/design/components/tooltip.mdx";

export const Route = createFileRoute("/design/components/tooltip")({
  component: TooltipRoute,
});

function TooltipRoute() {
  return <TooltipPage components={mdxComponents} />;
}
