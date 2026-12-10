import { readdirSync, readFileSync } from "node:fs";
import { basename, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it } from "vitest";

import { designNav } from "../src/design/nav";
import { getRouter } from "../src/router";

afterEach(cleanup);

// jsdom does not implement scrolling, and the router scrolls on every navigation.
window.scrollTo = () => undefined;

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

  it("lists the component pages alphabetically and marks the current one", async () => {
    await renderAt("/design/components/text");
    const nav = screen.getByRole("navigation", { name: "Design guidelines" });
    const componentLinks = within(nav)
      .getAllByRole("link")
      .map((link) => link.getAttribute("href"))
      .filter((href) => href?.startsWith("/design/components/"));
    expect(componentLinks).toEqual(["/design/components/button", "/design/components/text"]);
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

describe("component pages", () => {
  it.each(["button", "text"])(
    "shows usage notes and live demos on /design/components/%s",
    async (component) => {
      await renderAt(`/design/components/${component}`);
      expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(
        component[0]!.toUpperCase() + component.slice(1),
      );
      expect(screen.getByText("When to use")).toBeTruthy();
    },
  );

  it.each(
    ["button", "text"].flatMap((component) =>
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
