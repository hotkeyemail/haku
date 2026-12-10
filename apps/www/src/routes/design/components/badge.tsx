import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import BadgePage from "../../../content/design/components/badge.mdx";

export const Route = createFileRoute("/design/components/badge")({
  component: BadgeRoute,
});

function BadgeRoute() {
  return <BadgePage components={mdxComponents} />;
}
