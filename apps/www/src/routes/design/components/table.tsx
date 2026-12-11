import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import TablePage from "../../../content/design/components/table.mdx";

export const Route = createFileRoute("/design/components/table")({
  component: TableRoute,
});

function TableRoute() {
  return <TablePage components={mdxComponents} />;
}
