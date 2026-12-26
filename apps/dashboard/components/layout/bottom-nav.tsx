"use client";

import Link from "next/link";
import { usePathname } from "next/navigation";

import { cn } from "@/lib/utils";

import { DESTINATIONS, pageActive } from "./nav";

const cell =
  "mx-1 my-1.5 flex h-[64px] min-h-11 w-[calc(100%-8px)] flex-col items-center justify-center gap-1.5 rounded-lg text-[11px] font-medium transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-foreground";

export function BottomNav() {
  const pathname = usePathname();

  return (
    <nav aria-label="Main" className="fixed inset-x-0 bottom-0 z-30 border-t border-border bg-sidebar pb-[env(safe-area-inset-bottom)] md:hidden">
      <ul className="grid h-[76px] grid-cols-4">
        {DESTINATIONS.map(({ href, label, icon: Icon }) => {
          const active = pageActive(pathname, href);

          return (
            <li key={href} className="min-w-0">
              <Link href={href} aria-current={active ? "page" : undefined} className={cn(cell, active ? "bg-surface-selected text-foreground" : "text-secondary hover:text-foreground")}>
                <Icon className="size-5" strokeWidth={1.75} />
                <span className="max-w-full truncate px-0.5">{label}</span>
              </Link>
            </li>
          );
        })}
      </ul>
    </nav>
  );
}
