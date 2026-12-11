import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import EmptyPage from "../../../content/design/components/empty.mdx";

export const Route = createFileRoute("/design/components/empty")({
  component: EmptyRoute,
});

function EmptyRoute() {
  return <EmptyPage components={mdxComponents} />;
}
