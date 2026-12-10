/// <reference types="vite/client" />
import { HeadContent, Outlet, Scripts, createRootRoute } from "@tanstack/react-router";
import type { ReactNode } from "react";

import appCss from "../styles/app.css?url";
import { SiteHeader } from "../site/header";
import { ThemeProvider, defaultTheme } from "../site/theme";

export const Route = createRootRoute({
  head: () => ({
    meta: [
      { charSet: "utf-8" },
      { name: "viewport", content: "width=device-width, initial-scale=1" },
      { title: "haku." },
      {
        name: "description",
        content: "Haku is open-source email infrastructure, without the infrastructure.",
      },
    ],
    links: [
      { rel: "stylesheet", href: appCss },
      { rel: "icon", type: "image/svg+xml", href: "/favicon.svg" },
    ],
  }),
  shellComponent: RootDocument,
  component: RootLayout,
});

/** The document around every page. Its `dark` class is the default, before any script runs. */
function RootDocument({ children }: { children: ReactNode }) {
  return (
    // oxlint-disable-next-line better-tailwindcss/no-unknown-classes -- `dark` is the class the theme's dark variant reads, not a utility
    <html lang="en" className={defaultTheme === "dark" ? "dark" : undefined}>
      <head>
        <HeadContent />
      </head>
      <body>
        {children}
        <Scripts />
      </body>
    </html>
  );
}

function RootLayout() {
  return (
    <ThemeProvider>
      <SiteHeader />
      <Outlet />
    </ThemeProvider>
  );
}
