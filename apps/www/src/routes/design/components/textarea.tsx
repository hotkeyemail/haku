import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import TextareaPage from "../../../content/design/components/textarea.mdx";

export const Route = createFileRoute("/design/components/textarea")({
  component: TextareaRoute,
});

function TextareaRoute() {
  return <TextareaPage components={mdxComponents} />;
}
