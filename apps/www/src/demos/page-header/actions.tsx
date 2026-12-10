import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from "@haku/ui/components/breadcrumb";
import { Button } from "@haku/ui/components/button";
import {
  PageHeader,
  PageHeaderActions,
  PageHeaderDescription,
  PageHeaderRow,
  PageHeaderTitle,
} from "@haku/ui/components/page-header";

export function PageHeaderActionsDemo() {
  return (
    <PageHeader className="w-full">
      <Breadcrumb>
        <BreadcrumbList>
          <BreadcrumbItem>
            <BreadcrumbLink href="/design/components/page-header">main</BreadcrumbLink>
          </BreadcrumbItem>
          <BreadcrumbSeparator />
          <BreadcrumbItem>
            <BreadcrumbPage>Domains</BreadcrumbPage>
          </BreadcrumbItem>
        </BreadcrumbList>
      </Breadcrumb>
      <PageHeaderRow>
        <div>
          <PageHeaderTitle>example.com</PageHeaderTitle>
          <PageHeaderDescription>
            Publish these records at your DNS provider. Haku checks them every five minutes.
          </PageHeaderDescription>
        </div>
        <PageHeaderActions>
          <Button variant="outline">Check now</Button>
        </PageHeaderActions>
      </PageHeaderRow>
    </PageHeader>
  );
}
