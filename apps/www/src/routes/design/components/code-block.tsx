import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import CodeBlockPage from "../../../content/design/components/code-block.mdx";

export const Route = createFileRoute("/design/components/code-block")({
  component: CodeBlockRoute,
});

function CodeBlockRoute() {
  return <CodeBlockPage components={mdxComponents} />;
}
