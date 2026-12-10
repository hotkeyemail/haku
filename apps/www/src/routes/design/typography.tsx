import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../design/mdx-components";
import Typography from "../../content/design/typography.mdx";

export const Route = createFileRoute("/design/typography")({
  component: DesignTypography,
});

function DesignTypography() {
  return <Typography components={mdxComponents} />;
}
