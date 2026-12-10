import {
  Sidebar,
  SidebarContent,
  SidebarGroup,
  SidebarGroupLabel,
  SidebarMenu,
  SidebarMenuBadge,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarProvider,
} from "@haku/ui/components/sidebar";
import { RiGlobalLine, RiMailLine, RiSettings3Line } from "@remixicon/react";
import { Text } from "@haku/ui/components/text";

export function SidebarMenuDemo() {
  return (
    <SidebarProvider className="h-72 min-h-0 w-full">
      <Sidebar collapsible="none" className="border-r border-sidebar-border">
        <SidebarContent className="px-2 pt-2">
          <SidebarGroup>
            <SidebarGroupLabel>Instance main</SidebarGroupLabel>
            <SidebarMenu>
              {(
                [
                  ["Overview", RiGlobalLine, undefined, true],
                  ["Domains", RiGlobalLine, 3, false],
                  ["Mail accounts", RiMailLine, 3, false],
                  ["Settings", RiSettings3Line, undefined, false],
                ] as const
              ).map(([label, Icon, count, active]) => (
                <SidebarMenuItem key={label}>
                  <SidebarMenuButton isActive={active}>
                    <Icon />
                    <Text render={<span />}>{label}</Text>
                  </SidebarMenuButton>
                  {count !== undefined && <SidebarMenuBadge>{count}</SidebarMenuBadge>}
                </SidebarMenuItem>
              ))}
            </SidebarMenu>
          </SidebarGroup>
        </SidebarContent>
      </Sidebar>
    </SidebarProvider>
  );
}
