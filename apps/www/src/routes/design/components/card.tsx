import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import CardPage from "../../../content/design/components/card.mdx";

export const Route = createFileRoute("/design/components/card")({
  component: CardRoute,
});

function CardRoute() {
  return <CardPage components={mdxComponents} />;
}
