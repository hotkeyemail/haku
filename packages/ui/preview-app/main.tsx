// The @haku/ui playground: every component on its own (?page=components) and together in the
// console shell (?page=console). The design prototypes live on docs/ui-prototype-instrument-panel.
import { cn } from "@haku/ui/lib/utils";
import { textVariants } from "@haku/ui/components/text";
import "./preview.css";
import { StrictMode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { RiContrast2Line } from "@remixicon/react";
import { Toaster } from "@haku/ui/components/sonner";
import { TooltipProvider } from "@haku/ui/components/tooltip";
import { ComponentsGallery, sections, slug } from "./components-gallery";
import { BlocksGallery, blockSections } from "./blocks-gallery";
import { ConsoleDemo } from "./console-demo";

type Page = "components" | "blocks" | "console";
const PAGES = ["components", "blocks", "console"] as const;

function initial(): Page {
  const p = new URLSearchParams(location.search).get("page");
  return PAGES.find((x) => x === p) ?? "components";
}

function App() {
  const [page, setPage] = useState<Page>(initial);
  const [dark, setDark] = useState(true);

  useEffect(() => {
    document.documentElement.classList.toggle("dark", dark);
  }, [dark]);

  const list: readonly string[] = page === "blocks" ? blockSections : sections;
  const [active, setActive] = useState(() => location.hash.slice(1) || slug(list[0] ?? ""));

  // Highlight the section nearest the top of the viewport, below the sticky top bar.
  useEffect(() => {
    if (page === "console") return;
    const els = list
      .map((s) => document.getElementById(slug(s)))
      .filter((el): el is HTMLElement => el !== null);
    const visible = new Set<string>();
    const observer = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          if (e.isIntersecting) visible.add(e.target.id);
          else visible.delete(e.target.id);
        }
        const first = els.find((el) => visible.has(el.id));
        if (first) setActive(first.id);
      },
      { rootMargin: "-56px 0px -60% 0px" },
    );
    els.forEach((el) => observer.observe(el));
    return () => observer.disconnect();
  }, [page, list]);

  // On narrow screens the section list is a sideways strip: keep the active entry in view.
  useEffect(() => {
    const link = document.querySelector<HTMLElement>('aside[aria-label="Sections"] [aria-current]');
    const strip = link?.parentElement;
    if (!link || !strip || strip.scrollWidth <= strip.clientWidth) return;
    strip.scrollLeft = link.offsetLeft - (strip.clientWidth - link.offsetWidth) / 2;
  }, [active]);

  useEffect(() => {
    const url = new URL(location.href);
    url.searchParams.set("page", page);
    history.replaceState(null, "", url);
  }, [page]);

  return (
    <TooltipProvider>
      <Toaster theme={dark ? "dark" : "light"} position="bottom-left" />
      <div
        className={cn(
          textVariants({ size: "xs" }),
          "sticky top-0 z-40 flex h-10 items-center gap-1 border-b border-border bg-background px-4",
        )}
      >
        {PAGES.map((p) => (
          <button
            key={p}
            onClick={() => setPage(p)}
            aria-current={page === p ? "page" : undefined}
            className={cn(
              textVariants({ tone: "muted" }),
              "px-3 py-1 capitalize hover:fg-foreground aria-[current=page]:bg-muted aria-[current=page]:fg-foreground dark:aria-[current=page]:bg-muted/60",
            )}
          >
            {p}
          </button>
        ))}
        <button
          aria-label="Toggle theme"
          onClick={() => setDark(!dark)}
          className={cn(textVariants({ tone: "muted" }), "ml-auto p-1 hover:fg-foreground")}
        >
          <RiContrast2Line className="size-4" />
        </button>
      </div>

      {page === "console" ? (
        <ConsoleDemo />
      ) : (
        <div
          className={cn(
            textVariants({ tone: "foreground" }),
            "grid min-h-stage grid-cols-1 bg-background md:grid-cols-nav",
          )}
        >
          <aside
            aria-label="Sections"
            className={cn(
              textVariants({ size: "xs" }),
              "sticky top-10 z-30 flex gap-0.5 overflow-x-auto border-b border-border bg-background p-2 md:h-stage md:flex-col md:overflow-x-visible md:overflow-y-auto md:border-r md:border-b-0 md:p-3",
            )}
          >
            {list.map((s, n) => (
              <a
                key={s}
                href={`#${slug(s)}`}
                onClick={(e) => {
                  e.preventDefault();
                  const el = document.getElementById(slug(s));
                  if (!el) return;
                  const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
                  el.scrollIntoView({ behavior: reduced ? "auto" : "smooth", block: "start" });
                  const url = new URL(location.href);
                  url.hash = slug(s);
                  history.replaceState(null, "", url);
                  setActive(slug(s));
                }}
                aria-current={active === slug(s) ? "location" : undefined}
                className={cn(
                  textVariants({ tone: "muted" }),
                  "flex shrink-0 gap-3 px-2 py-1.5 whitespace-nowrap hover:fg-foreground aria-[current=location]:fg-foreground",
                )}
              >
                <span className="w-2 shrink-0">{active === slug(s) ? "›" : ""}</span>
                <span className={cn(textVariants({ tone: "muted" }), "tabular-nums")}>
                  {String(n + 1).padStart(2, "0")}
                </span>
                {s}
              </a>
            ))}
          </aside>
          <main className="min-w-0">
            {page === "blocks" ? <BlocksGallery /> : <ComponentsGallery />}
          </main>
        </div>
      )}
    </TooltipProvider>
  );
}

const root = document.getElementById("root");
if (!root) throw new Error("Missing #root element");

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
