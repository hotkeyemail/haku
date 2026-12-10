import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../design/mdx-components";
import Spacing from "../../content/design/spacing.mdx";

export const Route = createFileRoute("/design/spacing")({
  component: DesignSpacing,
});

function DesignSpacing() {
  return <Spacing components={mdxComponents} />;
}
