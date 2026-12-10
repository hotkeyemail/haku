import {
  Sidebar,
  SidebarContent,
  SidebarGroup,
  SidebarMenu,
  SidebarMenuItem,
  SidebarMenuSkeleton,
  SidebarProvider,
} from "@haku/ui/components/sidebar";

export function SidebarLoading() {
  return (
    <SidebarProvider className="h-40 min-h-0 w-full">
      <Sidebar collapsible="none" className="border-r border-sidebar-border">
        <SidebarContent className="px-2 pt-2">
          <SidebarGroup>
            <SidebarMenu>
              {[0, 1, 2].map((i) => (
                <SidebarMenuItem key={i}>
                  <SidebarMenuSkeleton showIcon />
                </SidebarMenuItem>
              ))}
            </SidebarMenu>
          </SidebarGroup>
        </SidebarContent>
      </Sidebar>
    </SidebarProvider>
  );
}
