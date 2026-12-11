import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import ChartPage from "../../../content/design/components/chart.mdx";

export const Route = createFileRoute("/design/components/chart")({
  component: ChartRoute,
});

function ChartRoute() {
  return <ChartPage components={mdxComponents} />;
}
