import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../design/mdx-components";
import Colors from "../../content/design/colors.mdx";

export const Route = createFileRoute("/design/colors")({
  component: DesignColors,
});

function DesignColors() {
  return <Colors components={mdxComponents} />;
}
