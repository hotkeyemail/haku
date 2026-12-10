import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import SparklinePage from "../../../content/design/components/sparkline.mdx";

export const Route = createFileRoute("/design/components/sparkline")({
  component: SparklineRoute,
});

function SparklineRoute() {
  return <SparklinePage components={mdxComponents} />;
}
