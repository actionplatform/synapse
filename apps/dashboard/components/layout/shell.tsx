"use client";

import { usePathname } from "next/navigation";
import { useEffect, type ReactNode } from "react";

import { PageLoader } from "@/components/ui/loader";
import { ClusterProvider, useCluster } from "@/lib/cluster";

import { BottomNav } from "./bottom-nav";
import { Login } from "./login";
import { DESTINATIONS, pageActive } from "./nav";
import { Sidebar } from "./sidebar";

function Frame({ children }: { children: ReactNode }) {
  const pathname = usePathname();
  const { ready, session, denied, login } = useCluster();

  useEffect(() => {
    const current = DESTINATIONS.find((item) => pageActive(pathname, item.href));

    document.title = current ? `${current.label} · synapse` : "synapse";
  }, [pathname]);

  if (!ready) {
    return <PageLoader label="Loading" />;
  }

  if (!session) {
    return <Login error={denied} onLogin={login} />;
  }

  return (
    <div className="min-h-screen bg-background md:flex">
      <Sidebar />

      <main className="min-h-screen min-w-0 pb-[calc(88px+env(safe-area-inset-bottom))] md:flex-1 md:pb-0">
        <div className="page-in w-full min-w-0 px-4 py-5 md:px-8 md:py-8 xl:px-9 xl:pt-9 xl:pb-16" key={pathname}>
          {children}
        </div>
      </main>

      <BottomNav />
    </div>
  );
}

export function Shell({ children }: { children: ReactNode }) {
  return (
    <ClusterProvider>
      <Frame>{children}</Frame>
    </ClusterProvider>
  );
}
