import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import BarChartPage from "../../../content/design/components/bar-chart.mdx";

export const Route = createFileRoute("/design/components/bar-chart")({
  component: BarChartRoute,
});

function BarChartRoute() {
  return <BarChartPage components={mdxComponents} />;
}
