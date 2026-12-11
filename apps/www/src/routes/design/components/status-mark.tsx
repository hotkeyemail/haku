import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import StatusMarkPage from "../../../content/design/components/status-mark.mdx";

export const Route = createFileRoute("/design/components/status-mark")({
  component: StatusMarkRoute,
});

function StatusMarkRoute() {
  return <StatusMarkPage components={mdxComponents} />;
}
