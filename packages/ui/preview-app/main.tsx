// The @haku/ui playground: every component on its own (?page=components) and together in the
// console shell (?page=console). The design prototypes live on docs/ui-prototype-instrument-panel.
import "./preview.css";
import { StrictMode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { RiContrast2Line } from "@remixicon/react";
import { Toaster } from "@haku/ui/components/sonner";
import { TooltipProvider } from "@haku/ui/components/tooltip";
import { ComponentsGallery, num, sections, slug } from "./components-gallery";
import { ConsoleDemo } from "./console-demo";

type Page = "components" | "console";

function initial(): Page {
  return new URLSearchParams(location.search).get("page") === "console" ? "console" : "components";
}

function App() {
  const [page, setPage] = useState<Page>(initial);
  const [dark, setDark] = useState(true);

  useEffect(() => {
    document.documentElement.classList.toggle("dark", dark);
  }, [dark]);

  const [active, setActive] = useState(() => location.hash.slice(1) || slug(sections[0]));

  // Highlight the section nearest the top of the viewport, below the sticky top bar.
  useEffect(() => {
    if (page !== "components") return;
    const els = sections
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
  }, [page]);

  useEffect(() => {
    const url = new URL(location.href);
    url.searchParams.set("page", page);
    history.replaceState(null, "", url);
  }, [page]);

  return (
    <TooltipProvider>
      <Toaster theme={dark ? "dark" : "light"} position="bottom-left" />
      <div className="sticky top-0 z-40 flex h-10 items-center gap-1 border-b border-border bg-background px-4 text-xs">
        {(["components", "console"] as const).map((p) => (
          <button
            key={p}
            onClick={() => setPage(p)}
            aria-current={page === p ? "page" : undefined}
            className="px-3 py-1 text-muted-foreground capitalize hover:text-foreground aria-[current=page]:bg-muted aria-[current=page]:text-foreground dark:aria-[current=page]:bg-muted/60"
          >
            {p}
          </button>
        ))}
        <button
          aria-label="Toggle theme"
          onClick={() => setDark(!dark)}
          className="ml-auto p-1 text-muted-foreground hover:text-foreground"
        >
          <RiContrast2Line className="size-4" />
        </button>
      </div>

      {page === "console" ? (
        <ConsoleDemo />
      ) : (
        <div className="grid min-h-[calc(100dvh-2.5rem)] grid-cols-[14.5rem_1fr] bg-background text-foreground">
          <aside className="sticky top-10 flex h-[calc(100dvh-2.5rem)] flex-col gap-0.5 overflow-y-auto border-r border-border p-3 text-xs">
            {sections.map((s) => (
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
                className="flex gap-3 px-2 py-1.5 text-muted-foreground hover:text-foreground aria-[current=location]:text-foreground"
              >
                <span className="w-2 shrink-0">{active === slug(s) ? "›" : ""}</span>
                <span className="text-muted-foreground tabular-nums">{num(s)}</span>
                {s}
              </a>
            ))}
          </aside>
          <ComponentsGallery />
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
