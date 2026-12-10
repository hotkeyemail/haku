import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import AlertPage from "../../../content/design/components/alert.mdx";

export const Route = createFileRoute("/design/components/alert")({
  component: AlertRoute,
});

function AlertRoute() {
  return <AlertPage components={mdxComponents} />;
}
