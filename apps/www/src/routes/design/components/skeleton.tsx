import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import SkeletonPage from "../../../content/design/components/skeleton.mdx";

export const Route = createFileRoute("/design/components/skeleton")({
  component: SkeletonRoute,
});

function SkeletonRoute() {
  return <SkeletonPage components={mdxComponents} />;
}
