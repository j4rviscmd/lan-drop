import type { Scope } from "@lib/types";

import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from "@ui/breadcrumb";
import { Fragment } from "react";
import { useTranslation } from "react-i18next";

interface BreadcrumbsProps {
  scope: Scope;
  cwd: string[];
  onNavigate: (scope: Scope, cwd: string[]) => void;
}

/** iPhone / [scope] / …cwd segments. Links jump; the last segment is static. */
export function Breadcrumbs({ scope, cwd, onNavigate }: BreadcrumbsProps) {
  const { t } = useTranslation();
  const scopeName = scope?.type === "app" ? scope.name : t("common.media");

  return (
    <Breadcrumb className="min-w-0">
      <BreadcrumbList className="flex-wrap text-[13px] [overflow-wrap:anywhere]">
        <BreadcrumbItem>
          <BreadcrumbLink asChild>
            <button type="button" onClick={() => onNavigate(null, [])}>
              iPhone
            </button>
          </BreadcrumbLink>
        </BreadcrumbItem>

        {scope ? (
          <>
            <BreadcrumbSeparator />
            <BreadcrumbItem>
              {cwd.length === 0 ? (
                <BreadcrumbPage>{scopeName}</BreadcrumbPage>
              ) : (
                <BreadcrumbLink asChild>
                  <button type="button" onClick={() => onNavigate(scope, [])}>
                    {scopeName}
                  </button>
                </BreadcrumbLink>
              )}
            </BreadcrumbItem>
          </>
        ) : null}

        {cwd.map((seg, i) => (
          // Why: stable path-prefix key — navigating changes the breadcrumb tail, and index-based
          // keys would remap React identity (plus trip biome's noArrayIndexKey).
          <Fragment key={cwd.slice(0, i + 1).join("/")}>
            <BreadcrumbSeparator />
            <BreadcrumbItem>
              {i + 1 === cwd.length ? (
                <BreadcrumbPage>{seg}</BreadcrumbPage>
              ) : (
                <BreadcrumbLink asChild>
                  <button type="button" onClick={() => onNavigate(scope, cwd.slice(0, i + 1))}>
                    {seg}
                  </button>
                </BreadcrumbLink>
              )}
            </BreadcrumbItem>
          </Fragment>
        ))}
      </BreadcrumbList>
    </Breadcrumb>
  );
}
