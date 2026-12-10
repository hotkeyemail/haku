import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../design/mdx-components";
import Brand from "../../content/design/brand.mdx";

export const Route = createFileRoute("/design/brand")({
  component: DesignBrand,
});

function DesignBrand() {
  return <Brand components={mdxComponents} />;
}
