/**
 * The pages of the design section, in sidebar order. A page is added here in the change that
 * creates its route, so the sidebar and the site test both see it. A group with no pages is left
 * out of the sidebar.
 */
export interface DesignNavItem {
  title: string;
  to: string;
}

export interface DesignNavGroup {
  title: string;
  items: DesignNavItem[];
}

export const designNav: DesignNavGroup[] = [
  {
    title: "Foundations",
    items: [
      { title: "Brand", to: "/design/brand" },
      { title: "Overview", to: "/design" },
      { title: "Colors", to: "/design/colors" },
      { title: "Typography", to: "/design/typography" },
      { title: "Icons", to: "/design/icons" },
      { title: "Density and spacing", to: "/design/spacing" },
      { title: "Glow", to: "/design/glow" },
      { title: "Words", to: "/design/words" },
    ],
  },
  {
    title: "Components",
    items: [
      { title: "Button", to: "/design/components/button" },
      { title: "Separator", to: "/design/components/separator" },
      { title: "Sheet", to: "/design/components/sheet" },
      { title: "Sidebar", to: "/design/components/sidebar" },
      { title: "Skeleton", to: "/design/components/skeleton" },
      { title: "Sparkline", to: "/design/components/sparkline" },
      { title: "Spinner", to: "/design/components/spinner" },
      { title: "Status", to: "/design/components/status" },
      { title: "StatusGlyph", to: "/design/components/status-glyph" },
      { title: "StatusMark", to: "/design/components/status-mark" },
      { title: "Steps", to: "/design/components/steps" },
      { title: "Switch", to: "/design/components/switch" },
      { title: "Table", to: "/design/components/table" },
      { title: "Tabs", to: "/design/components/tabs" },
      { title: "Text", to: "/design/components/text" },
      { title: "Textarea", to: "/design/components/textarea" },
      { title: "Toast", to: "/design/components/sonner" },
      { title: "Tooltip", to: "/design/components/tooltip" },
    ],
  },
  {
    title: "Examples",
    items: [
      { title: "Message viewer", to: "/design/examples/message-viewer" },
      { title: "Stat tile", to: "/design/examples/stat-tile" },
      { title: "Console", to: "/design/examples/console" },
    ],
  },
];
