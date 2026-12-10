import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import BreadcrumbPage from "../../../content/design/components/breadcrumb.mdx";

export const Route = createFileRoute("/design/components/breadcrumb")({
  component: BreadcrumbRoute,
});

function BreadcrumbRoute() {
  return <BreadcrumbPage components={mdxComponents} />;
}
