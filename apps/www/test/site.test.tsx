import { readdirSync, readFileSync } from "node:fs";
import { basename, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it } from "vitest";

import { colorTokens } from "../src/design/color-tokens";
import { designNav } from "../src/design/nav";
import { getRouter } from "../src/router";

afterEach(cleanup);

// jsdom does not implement scrolling, and the router scrolls on every navigation.
window.scrollTo = () => undefined;

// jsdom has no ResizeObserver, which the ledger and scroll area use to measure themselves.
class ResizeObserverStub {
  observe() {}
  unobserve() {}
  disconnect() {}
}
window.ResizeObserver = ResizeObserverStub as unknown as typeof ResizeObserver;

// jsdom has no Web Animations. The scroll area's viewport asks for running animations after it scrolls.
Element.prototype.getAnimations = () => [];

// jsdom does not implement media queries; the console reads them for motion and layout.
window.matchMedia = (query: string) =>
  ({
    matches: false,
    media: query,
    onchange: null,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
    addListener: () => undefined,
    removeListener: () => undefined,
    dispatchEvent: () => false,
  }) as MediaQueryList;

/** Loads `path` in the real router and renders the site at it, as the browser would. */
async function renderAt(path: string) {
  const router = getRouter();
  await router.navigate({ to: path });
  render(<RouterProvider router={router} />);
  return router;
}

/** The module names of `@haku/ui` components, such as `button` for `components/button.tsx`. */
const here = dirname(fileURLToPath(import.meta.url));
const componentsDir = resolve(here, "../../../packages/ui/src/components");
const components = readdirSync(componentsDir)
  .filter((file) => file.endsWith(".tsx"))
  .map((file) => basename(file, ".tsx"))
  .sort();

/** Components that still wait for a page under /design/components. Each migration ticket removes its entries. */
const waitingForPage = [
  "alert",
  "alert-dialog",
  "badge",
  "bar-chart",
  "breadcrumb",
  "card",
  "chart",
  "checkbox",
  "checklist",
  "code-block",
  "collapsible",
  "combobox",
  "command",
  "copy-field",
  "dialog",
  "divider",
  "separator",
  "sheet",
  "sidebar",
  "skeleton",
  "sonner",
  "sparkline",
  "spinner",
  "status",
  "status-glyph",
  "status-mark",
  "steps",
  "switch",
  "table",
  "tabs",
  "textarea",
  "tooltip",
];

/** The examples: reference code in `src/examples`, one page each. A `.tsx` file there is an example. */
const examplesDir = resolve(here, "../src/examples");
const examples = readdirSync(examplesDir)
  .filter((file) => file.endsWith(".tsx"))
  .map((file) => basename(file, ".tsx"))
  .sort();

/** Every demo module of a component, grouped in a folder named after it. */
const demosDir = resolve(here, "../src/demos");

function demoFiles(component: string) {
  const dir = resolve(demosDir, component);
  return readdirSync(dir)
    .filter((file) => file.endsWith(".tsx"))
    .map((file) => ({ file, source: readFileSync(resolve(dir, file), "utf8") }));
}

/** The source each code block on the page shows, as text. */
function shownSources() {
  return Array.from(document.querySelectorAll('[data-slot="code-block"] code')).map(
    (code) => code.textContent,
  );
}

describe("home page", () => {
  it("shows one sentence and links to GitHub and the design guidelines", async () => {
    await renderAt("/");
    expect(
      screen.getByText(
        "Haku is an open-source platform that makes creating and managing email infrastructure as simple as creating a database or deploying an application.",
      ),
    ).toBeTruthy();
    expect(screen.getByRole("link", { name: "GitHub" }).getAttribute("href")).toBe(
      "https://github.com/hotkeyemail/haku",
    );
    expect(screen.getByRole("link", { name: "Design guidelines" }).getAttribute("href")).toBe(
      "/design",
    );
  });
});

describe("header", () => {
  it("links the lockup to home on every page", async () => {
    await renderAt("/design");
    expect(screen.getByRole("link", { name: "haku." }).getAttribute("href")).toBe("/");
  });

  it("starts in dark mode and switches to light, naming the theme it switches to", async () => {
    await renderAt("/");
    expect(document.documentElement.classList.contains("dark")).toBe(true);
    const toggle = screen.getByRole("button", { name: "Switch to light theme" });
    fireEvent.click(toggle);
    expect(document.documentElement.classList.contains("dark")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: "Switch to dark theme" }));
    expect(document.documentElement.classList.contains("dark")).toBe(true);
  });
});

describe("design section", () => {
  it("renders the overview from MDX and marks its sidebar entry as the current page", async () => {
    await renderAt("/design");
    expect(screen.getByRole("heading", { level: 1, name: "Overview" })).toBeTruthy();
    expect(screen.getByRole("link", { name: "Overview" }).getAttribute("aria-current")).toBe(
      "page",
    );
  });

  it("lists the foundations in sidebar order", async () => {
    await renderAt("/design");
    const sidebar = screen.getByRole("navigation", { name: "Design guidelines" });
    const titles = within(sidebar)
      .getAllByRole("link")
      .map((link) => link.textContent);
    expect(titles.slice(0, 8)).toEqual([
      "Brand",
      "Overview",
      "Colors",
      "Typography",
      "Icons",
      "Density and spacing",
      "Glow",
      "Words",
    ]);
  });

  it("lists the component pages alphabetically and marks the current one", async () => {
    await renderAt("/design/components/text");
    const nav = screen.getByRole("navigation", { name: "Design guidelines" });
    const componentLinks = within(nav)
      .getAllByRole("link")
      .map((link) => link.getAttribute("href"))
      .filter((href) => href?.startsWith("/design/components/"));
    expect(componentLinks).toEqual([
      "/design/components/button",
      "/design/components/dropdown-menu",
      "/design/components/empty",
      "/design/components/field",
      "/design/components/input",
      "/design/components/input-group",
      "/design/components/kbd",
      "/design/components/label",
      "/design/components/ledger",
      "/design/components/logo",
      "/design/components/page-header",
      "/design/components/pagination",
      "/design/components/popover",
      "/design/components/progress-bar",
      "/design/components/radio-group",
      "/design/components/scroll-area",
      "/design/components/segmented-control",
      "/design/components/select",
      "/design/components/text",
    ]);
    expect(within(nav).getByRole("link", { name: "Text" }).getAttribute("aria-current")).toBe(
      "page",
    );
    expect(within(nav).getByRole("link", { name: "Button" }).getAttribute("aria-current")).toBe(
      null,
    );
  });

  it.each(designNav.flatMap((group) => group.items))(
    "renders $title at $to without throwing",
    async ({ title, to }) => {
      const router = await renderAt(to);
      expect(router.state.location.pathname).toBe(to);
      expect(router.state.matches.map((match) => match.status)).not.toContain("error");
      expect(screen.getByRole("heading", { level: 1, name: title })).toBeTruthy();
    },
  );
});

/** The title of a component page: its module name in sentence case, such as `Dropdown menu`. */
const titleOf = (component: string) => {
  const words = component.replace(/-/g, " ");
  return words[0]!.toUpperCase() + words.slice(1);
};

/** Component pages that exist, each checked for usage notes and demo source. */
const pages = [
  "button",
  "dropdown-menu",
  "empty",
  "field",
  "input",
  "input-group",
  "kbd",
  "label",
  "ledger",
  "logo",
  "page-header",
  "pagination",
  "popover",
  "progress-bar",
  "radio-group",
  "scroll-area",
  "segmented-control",
  "select",
  "text",
];

describe("brand page", () => {
  it("offers logo.svg for download and says clear space and minimum size are not decided", async () => {
    await renderAt("/design/brand");
    const download = screen.getByRole("link", { name: "Download logo.svg" });
    expect(download.getAttribute("href")).toBe("/brand/logo.svg");
    expect(download.hasAttribute("download")).toBe(true);
    expect(screen.getByText(/clear space and minimum size are not yet decided/i)).toBeTruthy();
    expect(screen.getByRole("link", { name: "#175" }).getAttribute("href")).toBe(
      "https://github.com/hotkeyemail/haku/issues/175",
    );
  });
});

describe("colors page", () => {
  it("shows every colour token in dark and light, with its meaning", async () => {
    await renderAt("/design/colors");
    const table = screen.getByRole("table", { name: "Colour tokens" });
    expect(within(table).getByRole("columnheader", { name: "Dark" })).toBeTruthy();
    expect(within(table).getByRole("columnheader", { name: "Light (provisional)" })).toBeTruthy();
    expect(within(table).getAllByRole("rowheader")).toHaveLength(colorTokens.length);
    for (const token of colorTokens) {
      const row = within(table).getByRole("rowheader", { name: token.name }).closest("tr");
      expect(row?.textContent).toContain(token.meaning);
      expect(row?.querySelectorAll("td")).toHaveLength(3);
    }
  });

  it("labels light mode as provisional and links to #166", async () => {
    await renderAt("/design/colors");
    expect(screen.getByRole("link", { name: "#166" }).getAttribute("href")).toBe(
      "https://github.com/hotkeyemail/haku/issues/166",
    );
  });
});

describe("typography page", () => {
  it("shows the five text sizes and every tone of Text", async () => {
    await renderAt("/design/typography");
    for (const size of ["xs", "sm", "base", "lg", "2xl"]) {
      expect(screen.getByText(size, { exact: true })).toBeTruthy();
    }
    for (const tone of [
      "foreground",
      "muted",
      "inverse",
      "success",
      "warning",
      "destructive",
      "info",
    ]) {
      expect(screen.getByText(tone, { exact: true })).toBeTruthy();
    }
  });
});

describe("icons page", () => {
  it("names the icon library and shows icons in the colour of their text", async () => {
    await renderAt("/design/icons");
    expect(screen.getByText(/Remix Icon/)).toBeTruthy();
    expect(screen.getByText(/Icons take the colour of the text around them\./)).toBeTruthy();
  });
});

describe("spacing page", () => {
  it("states the single medium density and the sizing step above shadcn", async () => {
    await renderAt("/design/spacing");
    expect(screen.getByRole("heading", { level: 2, name: "Density" })).toBeTruthy();
    expect(screen.getByRole("heading", { level: 2, name: "Sizing" })).toBeTruthy();
    expect(screen.getByRole("heading", { level: 2, name: "Spacing" })).toBeTruthy();
    expect(screen.getByText(/112\.5%/)).toBeTruthy();
  });
});

describe("glow page", () => {
  it("says where glow is allowed and where it is not", async () => {
    await renderAt("/design/glow");
    expect(screen.getByRole("heading", { level: 2, name: "Where glow is allowed" })).toBeTruthy();
    expect(screen.getByRole("heading", { level: 2, name: "Where glow is not" })).toBeTruthy();
  });
});

describe("words page", () => {
  it("covers sentence case, uppercase headings, error wording and glossary terms", async () => {
    await renderAt("/design/words");
    for (const name of ["Sentence case", "Headings", "Error wording", "Glossary terms"]) {
      expect(screen.getByRole("heading", { level: 2, name })).toBeTruthy();
    }
    expect(screen.getByRole("link", { name: "GLOSSARY.md" }).getAttribute("href")).toBe(
      "https://github.com/hotkeyemail/haku/blob/main/GLOSSARY.md",
    );
  });
});

describe("component pages", () => {
  it.each(pages)("shows usage notes and live demos on /design/components/%s", async (component) => {
    await renderAt(`/design/components/${component}`);
    // The page title comes first. A demo may render a heading of its own, such as PageHeaderTitle.
    expect(screen.getAllByRole("heading", { level: 1 })[0]!.textContent).toBe(titleOf(component));
    expect(screen.getByText("When to use")).toBeTruthy();
  });

  it.each(
    pages.flatMap((component) =>
      demoFiles(component).map(({ file, source }) => ({ component, file, source })),
    ),
  )(
    "shows the exact source of $component/$file beneath its demo",
    async ({ component, source }) => {
      await renderAt(`/design/components/${component}`);
      const expected = source.replace(/\n$/, "");
      await waitFor(() => expect(shownSources()).toContain(expected));
    },
  );
});

describe("example pages", () => {
  it.each(examples)(
    "says %s is reference code, removed once the console implements it, linking #176",
    async (name) => {
      await renderAt(`/design/examples/${name}`);
      expect(screen.getByText(/Reference code\./)).toBeTruthy();
      expect(screen.getByRole("link", { name: "#176" }).getAttribute("href")).toBe(
        "https://github.com/hotkeyemail/haku/issues/176",
      );
    },
  );

  it.each(examples)(
    "shows the exact source of the %s example and of each of its demos",
    async (name) => {
      await renderAt(`/design/examples/${name}`);
      const sources = [
        readFileSync(resolve(examplesDir, `${name}.tsx`), "utf8"),
        ...demoFiles(name).map(({ source }) => source),
      ].map((source) => source.replace(/\n$/, ""));
      await waitFor(() => {
        const shown = shownSources();
        for (const source of sources) expect(shown).toContain(source);
      });
    },
  );
});

describe("component coverage", () => {
  const routePaths = new Set(Object.keys(getRouter().routesByPath));
  const hasPage = (name: string) => routePaths.has(`/design/components/${name}`);

  it("gives every @haku/ui component a page or a place on the waiting list", () => {
    const uncovered = components.filter((name) => !hasPage(name) && !waitingForPage.includes(name));
    expect(uncovered).toEqual([]);
  });

  it("keeps the waiting list to components that exist and have no page yet", () => {
    const stale = waitingForPage.filter((name) => !components.includes(name) || hasPage(name));
    expect(stale).toEqual([]);
  });

  it("gives every example a page", () => {
    const missing = examples.filter((name) => !routePaths.has(`/design/examples/${name}`));
    expect(missing).toEqual([]);
  });
});
