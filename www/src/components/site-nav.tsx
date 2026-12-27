"use client";

import Link from "next/link";
import { useSelectedLayoutSegments } from "next/navigation";
import { site } from "../../site.config";

/**
 * Grida's logo geometry, with navigation owned by FX. A workflow's own page drops the
 * About | Workflows switch: there it reads as sections of that page, and the page links back.
 */
export function SiteNav() {
  const segments = useSelectedLayoutSegments();
  const segment = segments[0] ?? null;
  const detail = segments.length > 1;

  return <header className="absolute top-0 right-0 left-0 z-50">
    <nav aria-label="Main navigation" className="fx-site-container py-4 xl:py-8">
      <div className="grid h-9 grid-cols-[1fr_auto_1fr] grid-rows-1 items-center gap-3 lg:gap-8">
        <a href={site.home_url} className="flex items-center justify-center justify-self-start rounded-sm" aria-label="Grida home">
          <img src={`${site.base_path}/brand/grida-mark.svg`} width={20} height={20} className="block size-5" alt="" />
        </a>
        <div hidden={detail} className="flex items-center rounded-full bg-muted/95 p-1 shadow-[0_2px_8px_rgb(0_0_0/0.035)]">
          <Link href="/" aria-current={segment === null ? "page" : undefined}
            className="rounded-full px-4 py-2 text-sm font-medium text-zinc-600 hover:text-foreground aria-[current=page]:bg-white aria-[current=page]:text-foreground aria-[current=page]:shadow-sm sm:px-6">
            About
          </Link>
          <Link href="/workflows" aria-current={segment === "workflows" ? "page" : undefined}
            className="rounded-full px-4 py-2 text-sm font-medium text-zinc-600 hover:text-foreground aria-[current=page]:bg-white aria-[current=page]:text-foreground aria-[current=page]:shadow-sm sm:px-6">
            Workflows
          </Link>
        </div>
        <a href={site.guide_url} className={`col-start-3 flex h-9 items-center justify-self-end rounded-sm text-sm hover:text-foreground ${segment === null ? "text-foreground" : "text-muted-foreground"}`}>Docs</a>
      </div>
    </nav>
  </header>;
}
