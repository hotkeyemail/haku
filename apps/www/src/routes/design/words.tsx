import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../design/mdx-components";
import Words from "../../content/design/words.mdx";

export const Route = createFileRoute("/design/words")({
  component: DesignWords,
});

function DesignWords() {
  return <Words components={mdxComponents} />;
}
