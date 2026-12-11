import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../design/mdx-components";
import Icons from "../../content/design/icons.mdx";

export const Route = createFileRoute("/design/icons")({
  component: DesignIcons,
});

function DesignIcons() {
  return <Icons components={mdxComponents} />;
}
