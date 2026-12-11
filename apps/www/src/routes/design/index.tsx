import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../design/mdx-components";
import Overview from "../../content/design/overview.mdx";

export const Route = createFileRoute("/design/")({
  component: DesignOverview,
});

function DesignOverview() {
  return <Overview components={mdxComponents} />;
}
