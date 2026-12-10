import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import SonnerPage from "../../../content/design/components/sonner.mdx";

export const Route = createFileRoute("/design/components/sonner")({
  component: SonnerRoute,
});

function SonnerRoute() {
  return <SonnerPage components={mdxComponents} />;
}
