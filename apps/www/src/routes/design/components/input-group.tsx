import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import InputGroupPage from "../../../content/design/components/input-group.mdx";

export const Route = createFileRoute("/design/components/input-group")({
  component: InputGroupRoute,
});

function InputGroupRoute() {
  return <InputGroupPage components={mdxComponents} />;
}
