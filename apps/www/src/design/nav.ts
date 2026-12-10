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
      { title: "Dropdown menu", to: "/design/components/dropdown-menu" },
      { title: "Empty", to: "/design/components/empty" },
      { title: "Field", to: "/design/components/field" },
      { title: "Input", to: "/design/components/input" },
      { title: "Input group", to: "/design/components/input-group" },
      { title: "Kbd", to: "/design/components/kbd" },
      { title: "Label", to: "/design/components/label" },
      { title: "Ledger", to: "/design/components/ledger" },
      { title: "Logo", to: "/design/components/logo" },
      { title: "Page header", to: "/design/components/page-header" },
      { title: "Pagination", to: "/design/components/pagination" },
      { title: "Popover", to: "/design/components/popover" },
      { title: "Progress bar", to: "/design/components/progress-bar" },
      { title: "Radio group", to: "/design/components/radio-group" },
      { title: "Scroll area", to: "/design/components/scroll-area" },
      { title: "Segmented control", to: "/design/components/segmented-control" },
      { title: "Select", to: "/design/components/select" },
      { title: "Text", to: "/design/components/text" },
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
