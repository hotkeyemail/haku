import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import InputPage from "../../../content/design/components/input.mdx";

export const Route = createFileRoute("/design/components/input")({
  component: InputRoute,
});

function InputRoute() {
  return <InputPage components={mdxComponents} />;
}
