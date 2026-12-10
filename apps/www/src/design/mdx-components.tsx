import type { ComponentType, ReactNode } from "react";
import { Text } from "@haku/ui/components/text";

/**
 * How a design page's MDX draws its elements. Every visible string goes through `Text`, so the
 * page takes the same type scale as the rest of the site.
 */
export const mdxComponents: Record<string, ComponentType<{ children?: ReactNode }>> = {
  h1: ({ children }) => (
    <Text variant="heading" level={1} size="xl">
      {children}
    </Text>
  ),
  h2: ({ children }) => (
    <Text variant="heading" level={2} size="lg">
      {children}
    </Text>
  ),
  p: ({ children }) => <Text>{children}</Text>,
  ul: ({ children }) => <ul className="flex list-disc flex-col gap-2 pl-4">{children}</ul>,
  li: ({ children }) => <Text render={<li />}>{children}</Text>,
  code: ({ children }) => <Text variant="code">{children}</Text>,
};
