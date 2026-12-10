import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import CheckboxPage from "../../../content/design/components/checkbox.mdx";

export const Route = createFileRoute("/design/components/checkbox")({
  component: CheckboxRoute,
});

function CheckboxRoute() {
  return <CheckboxPage components={mdxComponents} />;
}
