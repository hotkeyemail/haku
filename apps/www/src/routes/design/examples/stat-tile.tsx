import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import StatTilePage from "../../../content/design/examples/stat-tile.mdx";

export const Route = createFileRoute("/design/examples/stat-tile")({
  component: StatTileRoute,
});

function StatTileRoute() {
  return <StatTilePage components={mdxComponents} />;
}
