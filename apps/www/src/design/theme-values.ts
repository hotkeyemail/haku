import themeCss from "@haku/ui/globals.css?raw";

/**
 * The colour values of the theme, read from its stylesheet, so the page can never show a value the
 * theme no longer has.
 */
const css = themeCss.replaceAll(/\/\*[\s\S]*?\*\//g, "");

/** The custom properties of every rule that matches, later rules winning. */
function declarations(rule: RegExp) {
  const found = new Map<string, string>();
  for (const [, body = ""] of css.matchAll(rule)) {
    for (const [, name = "", value = ""] of body.matchAll(/--([\w-]+)\s*:\s*([^;]+);/g)) {
      found.set(name, value.trim());
    }
  }
  return found;
}

const mapping = declarations(/@theme inline \{([^{}]*)\}/g);
const light = declarations(/:root,\s*\.light\s*\{([^{}]*)\}/g);
const dark = declarations(/^\s*\.dark\s*\{([^{}]*)\}/gm);

const themes = {
  light: new Map([...mapping, ...light]),
  dark: new Map([...mapping, ...light, ...dark]),
};

/** The names of every colour the theme gives a utility, such as `background` for `bg-background`. */
export const themeColorNames = [...mapping.keys()]
  .filter((name) => name.startsWith("color-"))
  .map((name) => name.slice("color-".length));

/** The CSS variable that holds a colour: `dither-blue` is set in `--dither-color-blue`. */
export function variableOf(name: string): string {
  return /^var\(--([\w-]+)\)$/.exec(mapping.get(`color-${name}`) ?? "")?.[1] ?? name;
}

/** The value a colour resolves to in a theme, following `var()` references. */
export function valueOf(name: string, theme: "dark" | "light"): string {
  let value = themes[theme].get(variableOf(name)) ?? "";
  let reference = /^var\(--([\w-]+)\)$/.exec(value);
  while (reference) {
    value = themes[theme].get(reference[1] ?? "") ?? "";
    reference = /^var\(--([\w-]+)\)$/.exec(value);
  }
  return value;
}
