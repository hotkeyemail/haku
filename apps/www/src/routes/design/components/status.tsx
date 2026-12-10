import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import StatusPage from "../../../content/design/components/status.mdx";

export const Route = createFileRoute("/design/components/status")({
  component: StatusRoute,
});

function StatusRoute() {
  return <StatusPage components={mdxComponents} />;
}
