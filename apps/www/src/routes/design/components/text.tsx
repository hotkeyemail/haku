import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import TextPage from "../../../content/design/components/text.mdx";

export const Route = createFileRoute("/design/components/text")({
  component: TextRoute,
});

function TextRoute() {
  return <TextPage components={mdxComponents} />;
}
