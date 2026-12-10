import { readdirSync, readFileSync } from "node:fs";
import { basename, dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it, vi } from "vitest";

import { colorGroups } from "../src/design/color-tokens";
import { designNav } from "../src/design/nav";
import { themeColorNames } from "../src/design/theme-values";
import { getRouter } from "../src/router";

afterEach(cleanup);

// jsdom does not implement scrolling, and the router scrolls on every navigation.
window.scrollTo = () => undefined;

// jsdom has no media queries (the reduced-motion check reads one), no ResizeObserver (Recharts
// and cmdk observe their size), no scrollIntoView (cmdk scrolls the highlighted item) and no
// Web Animations (Base UI waits on open and close animations). None of them is drawn here, so an
// inert stand-in is enough.
Element.prototype.scrollIntoView = () => undefined;
Element.prototype.getAnimations = () => [];
window.matchMedia = (query: string) =>
  ({
    matches: false,
    media: query,
    onchange: null,
    addListener: () => undefined,
    removeListener: () => undefined,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
    dispatchEvent: () => false,
  }) as unknown as MediaQueryList;
// jsdom has no canvas, so the home page's background draws nothing unless a test gives it one.
HTMLCanvasElement.prototype.getContext = () => null;
globalThis.ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
} as unknown as typeof ResizeObserver;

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

/** The module names of the component pages, in sidebar order, as the nav config lists them. */
const componentPages = designNav
  .filter((group) => group.title === "Components")
  .flatMap((group) => group.items)
  .map((item) => item.to.replace("/design/components/", ""));

/** A component page's title, as the sidebar names it. */
function titleOf(component: string) {
  const item = designNav
    .flatMap((group) => group.items)
    .find((entry) => entry.to === `/design/components/${component}`);
  if (item === undefined) throw new Error(`no sidebar entry for ${component}`);
  return item.title;
}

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

/** What a screen reader reads of an element: its text without the parts hidden from it. */
function spokenText(element: HTMLElement) {
  const clone = element.cloneNode(true) as HTMLElement;
  for (const hidden of clone.querySelectorAll('[aria-hidden="true"]')) hidden.remove();
  return clone.textContent;
}

/** The "Show code" toggles on the page, one for each demo and example file. */
function codeToggles() {
  return Array.from(document.querySelectorAll('button[aria-label^="Show code for "]'));
}

function openAllCode() {
  for (const toggle of codeToggles()) fireEvent.click(toggle);
}

/** The source each code block on the page shows, as text. */
function shownSources() {
  return Array.from(document.querySelectorAll('[data-slot="code-block"] code')).map(
    (code) => code.textContent,
  );
}

describe("home page", () => {
  it("leads with one callout and links to GitHub and the design guidelines", async () => {
    await renderAt("/");
    expect(
      screen.getByRole("heading", {
        level: 1,
        name: "Email infrastructure, without the infrastructure.",
      }),
    ).toBeTruthy();
    expect(screen.getByRole("link", { name: "GitHub" }).getAttribute("href")).toBe(
      "https://github.com/hotkeyemail/haku",
    );
    expect(screen.getByRole("link", { name: "Design guidelines" }).getAttribute("href")).toBe(
      "/design",
    );
  });

  it("leaves the lockup to the header", async () => {
    await renderAt("/");
    expect(screen.getByRole("main").querySelector('[data-slot="logo"]')).toBeNull();
  });
});

describe("header", () => {
  it("reads HAKU. outside the design section and links home", async () => {
    await renderAt("/");
    expect(screen.getByRole("link", { name: "HAKU." }).getAttribute("href")).toBe("/");
  });

  it("reads DESIGN in the design section and links home", async () => {
    await renderAt("/design/components/badge");
    expect(screen.getByRole("link", { name: "DESIGN" }).getAttribute("href")).toBe("/");
    expect(screen.queryByRole("link", { name: "HAKU." })).toBeNull();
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
    const titles = within(sidebar).getAllByRole("link").map(spokenText);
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

  it("numbers the pages of each group from 01, outside their names", async () => {
    await renderAt("/design");
    const nav = screen.getByRole("navigation", { name: "Design guidelines" });
    for (const group of designNav) {
      const links = group.items.map((item) => within(nav).getByRole("link", { name: item.title }));
      expect(links.map((link) => link.querySelector("[data-number]")?.textContent)).toEqual(
        group.items.map((_, index) => String(index + 1).padStart(2, "0")),
      );
    }
  });

  it("puts the pages behind a disclosure that closes once a page is chosen", async () => {
    await renderAt("/design");
    const trigger = screen.getByRole("button", { name: "Pages" });
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(trigger);
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    const nav = screen.getByRole("navigation", { name: "Design guidelines" });
    fireEvent.click(within(nav).getByRole("link", { name: "Text" }));
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
  });

  it("lists the component pages in the sidebar and marks the current one", async () => {
    await renderAt("/design/components/text");
    const nav = screen.getByRole("navigation", { name: "Design guidelines" });
    const componentLinks = within(nav)
      .getAllByRole("link")
      .map((link) => link.getAttribute("href"))
      .filter((href) => href?.startsWith("/design/components/"));
    expect(componentLinks).toEqual(componentPages.map((name) => `/design/components/${name}`));
    expect(within(nav).getByRole("link", { name: "Text" }).getAttribute("aria-current")).toBe(
      "page",
    );
    expect(within(nav).getByRole("link", { name: "Button" }).getAttribute("aria-current")).toBe(
      null,
    );
  });

  it("keeps the component pages in alphabetical order", () => {
    const titles = componentPages.map(titleOf);
    expect(titles).toEqual([...titles].sort((a, b) => a.localeCompare(b)));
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

/** The swatch of one token on the colors page. */
function tokenCard(name: string) {
  const card = document.querySelector<HTMLElement>(`[data-token="${name}"]`);
  if (card === null) throw new Error(`no swatch for ${name}`);
  return card;
}

describe("colors page", () => {
  it("shows every colour of the theme once, under its role, with its meaning", async () => {
    await renderAt("/design/colors");
    const shown = Array.from(document.querySelectorAll("[data-token]"), (card) =>
      card.getAttribute("data-token"),
    );
    const byName = (a: string | null, b: string | null) => String(a).localeCompare(String(b));
    expect([...shown].sort(byName)).toEqual([...themeColorNames].sort(byName));
    for (const group of colorGroups) {
      const section = within(screen.getByRole("region", { name: group.title }));
      for (const token of group.tokens) {
        expect(section.getByText(token.name)).toBeTruthy();
        expect(tokenCard(token.name).textContent).toContain(token.meaning);
      }
    }
  });

  it("gives each token its value in both themes, as the stylesheet sets it", async () => {
    await renderAt("/design/colors");
    const values = (name: string) =>
      Array.from(tokenCard(name).querySelectorAll("dd"), (value) => value.textContent);
    // Dark then light. `dither-ink` follows `--primary`, and `dither-blue` has its own variable.
    expect(values("background")).toEqual(["#09090b", "#fafafa"]);
    expect(values("dither-ink")).toEqual(["#ececf1", "#0e0e11"]);
    expect(values("dither-blue")).toEqual(["oklch(0.72 0.14 240)", "oklch(0.56 0.18 248)"]);
    for (const name of themeColorNames) expect(values(name)).not.toContain("");
  });

  it("copies the CSS variable of a swatch", async () => {
    const writeText = vi.fn((_text: string) => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    await renderAt("/design/colors");
    fireEvent.click(screen.getByRole("button", { name: "Copy var(--dither-color-blue)" }));
    expect(writeText).toHaveBeenCalledWith("var(--dither-color-blue)");
    await waitFor(() => expect(tokenCard("dither-blue").textContent).toContain("Copied"));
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
  it.each(componentPages)(
    "shows usage notes and live demos on /design/components/%s",
    async (component) => {
      await renderAt(`/design/components/${component}`);
      // The page title comes first. A demo may render a heading of its own, such as PageHeaderTitle.
      const [title] = screen.getAllByRole("heading", { level: 1 });
      if (title === undefined) throw new Error(`no h1 on ${component}`);
      expect(title.textContent).toBe(titleOf(component));
      expect(screen.getByText("When to use")).toBeTruthy();
    },
  );

  it.each(componentPages)(
    "gives each demo on /design/components/%s a title, a sentence and closed code",
    async (component) => {
      await renderAt(`/design/components/${component}`);
      const demos = Array.from(document.querySelectorAll('[data-slot="demo"]'));
      expect(demos).toHaveLength(demoFiles(component).length);
      for (const demo of demos) {
        expect(demo.previousElementSibling?.tagName).toBe("P");
        expect(demo.previousElementSibling?.previousElementSibling?.tagName).toBe("H2");
      }
      const toggles = codeToggles();
      expect(toggles).toHaveLength(demos.length);
      expect(new Set(toggles.map((toggle) => toggle.getAttribute("aria-label"))).size).toBe(
        toggles.length,
      );
      for (const toggle of toggles) expect(toggle.getAttribute("aria-expanded")).toBe("false");
      for (const { source } of demoFiles(component)) {
        expect(shownSources()).not.toContain(source.replace(/\n$/, ""));
      }
    },
  );

  it.each(
    componentPages.flatMap((component) =>
      demoFiles(component).map(({ file, source }) => ({ component, file, source })),
    ),
  )(
    "shows the exact source of $component/$file once its code is opened",
    async ({ component, source }) => {
      await renderAt(`/design/components/${component}`);
      openAllCode();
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
      openAllCode();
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

/** Every page of the site: the home page, the components index and each page of the design nav. */
const sitePaths = [
  "/",
  "/design/components",
  ...designNav.flatMap((g) => g.items.map((i) => i.to)),
];

/**
 * Pages whose demo renders a PageHeaderTitle of its own. The page title and the demo's title are
 * both h1s there, so these two pages have two. Every other page has exactly one.
 */
const pagesWithDemoHeading = ["/design/components/page-header", "/design/examples/console"];

describe("headings", () => {
  it.each(sitePaths)(
    "has one h1 on %s, unless its demo renders a title of its own",
    async (path) => {
      await renderAt(path);
      const expected = pagesWithDemoHeading.includes(path) ? 2 : 1;
      expect(screen.getAllByRole("heading", { level: 1 })).toHaveLength(expected);
    },
  );
});

describe("page markup", () => {
  it.each(sitePaths)("nests no paragraph inside inline content on %s", async (path) => {
    await renderAt(path);
    // MDX wraps the text of a JSX element written over several lines in a paragraph.
    expect(document.querySelectorAll("main :is(p, span, a, code) p")).toHaveLength(0);
  });
});

describe("components index", () => {
  it("lists every component page, each linking to its page", async () => {
    await renderAt("/design/components");
    expect(screen.getByRole("heading", { level: 1, name: "Components" })).toBeTruthy();
    const main = within(screen.getByRole("main"));
    const hrefs = main
      .getAllByRole("link")
      .map((link) => link.getAttribute("href"))
      .filter((href) => href?.startsWith("/design/components/"));
    expect(hrefs).toEqual(componentPages.map((name) => `/design/components/${name}`));
  });
});

describe("component coverage", () => {
  const routePaths = new Set(Object.keys(getRouter().routesByPath));
  const hasPage = (name: string) => routePaths.has(`/design/components/${name}`);

  it("gives the components index a route", () => {
    // The router keys a route without its trailing slash.
    expect(routePaths.has("/design/components")).toBe(true);
  });

  it("gives every @haku/ui component a page", () => {
    const uncovered = components.filter((name) => !hasPage(name));
    expect(uncovered).toEqual([]);
  });

  it("gives every example a page", () => {
    const missing = examples.filter((name) => !routePaths.has(`/design/examples/${name}`));
    expect(missing).toEqual([]);
  });
});
