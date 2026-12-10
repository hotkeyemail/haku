import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import ComboboxPage from "../../../content/design/components/combobox.mdx";

export const Route = createFileRoute("/design/components/combobox")({
  component: ComboboxRoute,
});

function ComboboxRoute() {
  return <ComboboxPage components={mdxComponents} />;
}
