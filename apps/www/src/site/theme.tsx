import { createContext, use, useEffect, useMemo, useState, type ReactNode } from "react";

export type Theme = "dark" | "light";

/** The theme a reader sees first. The root document starts with the same class, so the two agree. */
export const defaultTheme: Theme = "dark";

interface ThemeState {
  theme: Theme;
  toggle: () => void;
}

const ThemeContext = createContext<ThemeState | null>(null);

/**
 * Holds the theme of the site. The `dark` class on `<html>` is what the theme tokens in `@haku/ui`
 * read, so the class follows the state.
 */
export function ThemeProvider({ children }: { children: ReactNode }) {
  const [theme, setTheme] = useState<Theme>(defaultTheme);

  useEffect(() => {
    document.documentElement.classList.toggle("dark", theme === "dark");
  }, [theme]);

  const value = useMemo<ThemeState>(
    () => ({
      theme,
      toggle: () => setTheme((current) => (current === "dark" ? "light" : "dark")),
    }),
    [theme],
  );

  return <ThemeContext value={value}>{children}</ThemeContext>;
}

export function useTheme(): ThemeState {
  const state = use(ThemeContext);
  if (state === null) throw new Error("useTheme must be used inside ThemeProvider");
  return state;
}
