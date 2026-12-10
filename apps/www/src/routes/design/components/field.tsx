import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import FieldPage from "../../../content/design/components/field.mdx";

export const Route = createFileRoute("/design/components/field")({
  component: FieldRoute,
});

function FieldRoute() {
  return <FieldPage components={mdxComponents} />;
}
