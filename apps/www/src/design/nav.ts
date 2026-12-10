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
      { title: "Alert", to: "/design/components/alert" },
      { title: "Alert dialog", to: "/design/components/alert-dialog" },
      { title: "Badge", to: "/design/components/badge" },
      { title: "Bar chart", to: "/design/components/bar-chart" },
      { title: "Breadcrumb", to: "/design/components/breadcrumb" },
      { title: "Button", to: "/design/components/button" },
      { title: "Card", to: "/design/components/card" },
      { title: "Chart", to: "/design/components/chart" },
      { title: "Checkbox", to: "/design/components/checkbox" },
      { title: "Checklist", to: "/design/components/checklist" },
      { title: "Code block", to: "/design/components/code-block" },
      { title: "Collapsible", to: "/design/components/collapsible" },
      { title: "Combobox", to: "/design/components/combobox" },
      { title: "Command", to: "/design/components/command" },
      { title: "Copy field", to: "/design/components/copy-field" },
      { title: "Dialog", to: "/design/components/dialog" },
      { title: "Divider", to: "/design/components/divider" },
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
