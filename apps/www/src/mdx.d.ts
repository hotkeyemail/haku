// A page written in MDX is a component. `components` replaces the elements it renders, which is
// how the site draws its headings and text with `Text`.
declare module "*.mdx" {
  import type { ComponentType, ReactNode } from "react";

  const Page: ComponentType<{
    components?: Record<string, ComponentType<{ children?: ReactNode }>>;
  }>;
  export default Page;
}
