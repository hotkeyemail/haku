import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import StatusGlyphPage from "../../../content/design/components/status-glyph.mdx";

export const Route = createFileRoute("/design/components/status-glyph")({
  component: StatusGlyphRoute,
});

function StatusGlyphRoute() {
  return <StatusGlyphPage components={mdxComponents} />;
}
