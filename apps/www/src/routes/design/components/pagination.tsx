import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import PaginationPage from "../../../content/design/components/pagination.mdx";

export const Route = createFileRoute("/design/components/pagination")({
  component: PaginationRoute,
});

function PaginationRoute() {
  return <PaginationPage components={mdxComponents} />;
}
