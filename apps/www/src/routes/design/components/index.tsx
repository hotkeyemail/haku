import { Link, createFileRoute } from "@tanstack/react-router";
import {
  PageHeader,
  PageHeaderDescription,
  PageHeaderTitle,
} from "@haku/ui/components/page-header";
import { Text } from "@haku/ui/components/text";

import { designNav } from "../../../design/nav";

export const Route = createFileRoute("/design/components/")({
  component: ComponentsIndex,
});

/** The component pages in sidebar order. Read from the nav config, so this list never drifts from the sidebar. */
const componentPages = designNav
  .filter((group) => group.title === "Components")
  .flatMap((group) => group.items);

function ComponentsIndex() {
  return (
    <div className="flex flex-col gap-8">
      <PageHeader>
        <PageHeaderTitle>Components</PageHeaderTitle>
        <PageHeaderDescription>
          Every component in @haku/ui, with its usage notes and live demos.
        </PageHeaderDescription>
      </PageHeader>
      <ul className="flex flex-col gap-2">
        {componentPages.map((item) => (
          <li key={item.to}>
            <Text
              render={<Link to={item.to} />}
              tone="foreground"
              className="underline decoration-dotted underline-offset-4"
            >
              {item.title}
            </Text>
          </li>
        ))}
      </ul>
    </div>
  );
}
