import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../design/mdx-components";
import Glow from "../../content/design/glow.mdx";

export const Route = createFileRoute("/design/glow")({
  component: DesignGlow,
});

function DesignGlow() {
  return <Glow components={mdxComponents} />;
}
