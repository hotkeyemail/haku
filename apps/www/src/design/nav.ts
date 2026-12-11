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
      { title: "Context menu", to: "/design/components/context-menu" },
      { title: "Copy field", to: "/design/components/copy-field" },
      { title: "Dialog", to: "/design/components/dialog" },
      { title: "Divider", to: "/design/components/divider" },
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
