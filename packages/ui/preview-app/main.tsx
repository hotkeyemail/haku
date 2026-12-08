// PROTOTYPE — the playground now shows the console as UI blocks, in two styles.
// ?variant=keyboard (C3 keyboard ledger) or ?variant=panel (B instrument panel).
// The earlier component playground is saved on docs/ui-prototype-instrument-panel.
import "./preview.css";
import { StrictMode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { RiArrowLeftSLine, RiArrowRightSLine, RiContrast2Line } from "@remixicon/react";
import { MixBlocks } from "./prototype-blocks-mix";
import { KeyboardBlocks } from "./prototype-blocks-keyboard";
import { PanelBlocks } from "./prototype-blocks-panel";

const variants = {
  mix: { name: "Mix", Page: MixBlocks },
  keyboard: { name: "Keyboard ledger", Page: KeyboardBlocks },
  panel: { name: "Instrument panel", Page: PanelBlocks },
} as const;
type V = keyof typeof variants;
const keys = Object.keys(variants) as V[];

function initial(): V {
  const v = new URLSearchParams(location.search).get("variant");
  return keys.includes(v as V) ? (v as V) : "mix";
}

function App() {
  const [v, setV] = useState<V>(initial);
  const [dark, setDark] = useState(true);

  useEffect(() => {
    document.documentElement.classList.toggle("dark", dark);
    document.documentElement.dataset.case = "5";
  }, [dark]);

  useEffect(() => {
    const url = new URL(location.href);
    url.searchParams.set("variant", v);
    history.replaceState(null, "", url);
  }, [v]);

  const step = (d: number) =>
    setV((x) => keys[(keys.indexOf(x) + d + keys.length) % keys.length] as V);
  const { Page } = variants[v];

  return (
    <>
      <Page />
      {!import.meta.env.PROD && (
        <div className="fixed right-4 bottom-14 z-50 flex items-center gap-1 bg-foreground px-2 py-1.5 text-xs text-background shadow-2xl">
          <button aria-label="Previous variant" onClick={() => step(-1)} className="p-1">
            <RiArrowLeftSLine className="size-4" />
          </button>
          <span className="w-36 text-center">{variants[v].name}</span>
          <button aria-label="Next variant" onClick={() => step(1)} className="p-1">
            <RiArrowRightSLine className="size-4" />
          </button>
          <span className="mx-1 h-4 w-px bg-background/30" />
          <button aria-label="Toggle theme" onClick={() => setDark(!dark)} className="p-1">
            <RiContrast2Line className="size-4" />
          </button>
        </div>
      )}
    </>
  );
}

const root = document.getElementById("root");
if (!root) throw new Error("Missing #root element");

createRoot(root).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
