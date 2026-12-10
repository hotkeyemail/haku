import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import CopyFieldPage from "../../../content/design/components/copy-field.mdx";

export const Route = createFileRoute("/design/components/copy-field")({
  component: CopyFieldRoute,
});

function CopyFieldRoute() {
  return <CopyFieldPage components={mdxComponents} />;
}
