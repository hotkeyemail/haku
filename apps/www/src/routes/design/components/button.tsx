import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import ButtonPage from "../../../content/design/components/button.mdx";

export const Route = createFileRoute("/design/components/button")({
  component: ButtonRoute,
});

function ButtonRoute() {
  return <ButtonPage components={mdxComponents} />;
}
