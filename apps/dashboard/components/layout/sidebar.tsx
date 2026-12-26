"use client";

import { LogOut, PanelLeftClose, PanelLeftOpen } from "lucide-react";
import Link from "next/link";
import { usePathname } from "next/navigation";
import { useCallback, useEffect, useState } from "react";

import { Logo } from "@/components/logo";
import { Tooltip } from "@/components/ui/tooltip";
import { useCluster } from "@/lib/cluster";
import { cn } from "@/lib/utils";

import { DESTINATIONS, pageActive } from "./nav";

const STORAGE = "synapse-rail";
const SHORTCUT = "[";
const focus = "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-foreground";
const idle = "text-secondary hover:bg-surface-hover hover:text-foreground";

const typing = (target: EventTarget | null) =>
  target instanceof HTMLElement && (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName));

function useRail() {
  const [expanded, setExpanded] = useState(true);

  useEffect(() => {
    setExpanded(localStorage.getItem(STORAGE) !== "collapsed");
  }, []);

  const toggle = useCallback(() => {
    setExpanded((value) => {
      localStorage.setItem(STORAGE, value ? "collapsed" : "expanded");
      return !value;
    });
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== SHORTCUT || event.metaKey || event.ctrlKey || event.altKey || typing(event.target)) {
        return;
      }

      toggle();
    };

    document.addEventListener("keydown", onKey);

    return () => document.removeEventListener("keydown", onKey);
  }, [toggle]);

  return { expanded, toggle };
}

export function Sidebar() {
  const pathname = usePathname();
  const { error, logout } = useCluster();
  const { expanded, toggle } = useRail();

  const item = cn("relative flex shrink-0 items-center rounded-[10px] transition-colors", focus, expanded ? "h-10 w-full gap-3 px-3 text-sm" : "h-10 w-14 justify-center");
  const Toggle = expanded ? PanelLeftClose : PanelLeftOpen;

  return (
    <>
      <div className="sticky top-0 hidden h-screen shrink-0 self-start md:flex">
        <div
          className={cn(
            "flex flex-col border-r border-border bg-sidebar py-3.5 transition-[width] duration-200 ease-out motion-reduce:transition-none",
            expanded ? "w-[232px] items-stretch px-3" : "w-[72px] items-center",
          )}
        >
          <div className="flex h-10 items-center gap-2.5 px-1.5">
            <Logo className="size-6" />
            {expanded && <span className="text-[15px] font-semibold">synapse</span>}
          </div>

          <nav aria-label="Main" className={cn("mt-3.5 flex min-h-0 flex-1 flex-col overflow-y-auto py-0.5", expanded ? "gap-0.5" : "items-center gap-1.5")}>
            {expanded && <div className="px-3 pb-1 text-[11px] font-medium tracking-wide text-muted-foreground uppercase">Cluster</div>}

            {DESTINATIONS.map(({ href, label, short, icon: Icon }) => {
              const active = pageActive(pathname, href);

              return (
                <Link
                  key={href}
                  href={href}
                  aria-label={expanded ? undefined : label}
                  aria-current={active ? "page" : undefined}
                  className={cn(item, !expanded && "h-[52px] flex-col gap-1.5", active ? "bg-surface-selected text-foreground" : idle)}
                >
                  <Icon className={expanded ? "size-[18px] shrink-0" : "size-5"} strokeWidth={1.75} aria-hidden="true" />
                  {expanded ? <span className="flex-1 truncate">{label}</span> : <span className="text-[10px] leading-none">{short}</span>}
                </Link>
              );
            })}
          </nav>

          <div className={cn("mt-3.5 flex flex-col gap-1.5", !expanded && "items-center")}>
            {expanded && <span className={cn("px-3 font-mono text-[11px]", error ? "text-status-bad" : "text-muted-foreground")}>{error || "connected"}</span>}

            <Tooltip label={expanded ? "Collapse menu" : "Expand menu"} shortcut={SHORTCUT} className={expanded ? "flex" : undefined}>
              <button type="button" aria-expanded={expanded} onClick={toggle} className={cn(item, idle)}>
                <Toggle className="size-[18px] shrink-0" strokeWidth={1.75} aria-hidden="true" />
                {expanded && <span className="flex-1 text-left">Collapse</span>}
              </button>
            </Tooltip>

            <button type="button" title="Sign out" aria-label="Sign out" onClick={logout} className={cn(item, idle)}>
              <LogOut className="size-[18px] shrink-0" strokeWidth={1.75} aria-hidden="true" />
              {expanded && <span className="flex-1 text-left">Sign out</span>}
            </button>
          </div>
        </div>
      </div>

      <header className="sticky top-0 z-30 flex h-14 items-center gap-2.5 border-b border-border bg-sidebar pr-1.5 pl-4 md:hidden">
        <Logo />
        <span className="text-[15px] font-semibold">synapse</span>
        <span className={cn("ml-auto font-mono text-[11px]", error ? "text-status-bad" : "text-muted-foreground")}>{error || "connected"}</span>

        <button type="button" aria-label="Sign out" onClick={logout} className={cn("flex size-11 items-center justify-center rounded-md", idle, focus)}>
          <LogOut className="size-[18px]" strokeWidth={1.75} />
        </button>
      </header>
    </>
  );
}
