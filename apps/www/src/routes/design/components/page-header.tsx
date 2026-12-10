import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import PageHeaderPage from "../../../content/design/components/page-header.mdx";

export const Route = createFileRoute("/design/components/page-header")({
  component: PageHeaderRoute,
});

function PageHeaderRoute() {
  return <PageHeaderPage components={mdxComponents} />;
}
