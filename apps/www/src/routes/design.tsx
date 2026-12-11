import { Outlet, createFileRoute } from "@tanstack/react-router";

import { DesignSidebar } from "../design/sidebar";

export const Route = createFileRoute("/design")({
  component: DesignLayout,
});

function DesignLayout() {
  return (
    <div className="flex flex-col md:flex-row">
      <DesignSidebar />
      <main className="min-w-0 flex-1 px-4 py-8 md:px-8">
        <div className="mx-auto max-w-4xl page-flow">
          <Outlet />
        </div>
      </main>
    </div>
  );
}
