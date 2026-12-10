import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import RadioGroupPage from "../../../content/design/components/radio-group.mdx";

export const Route = createFileRoute("/design/components/radio-group")({
  component: RadioGroupRoute,
});

function RadioGroupRoute() {
  return <RadioGroupPage components={mdxComponents} />;
}
