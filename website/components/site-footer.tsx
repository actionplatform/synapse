import Link from "next/link";
import { Logo } from "@/components/logo";

const container = "mx-auto w-full max-w-[1400px] px-5 md:px-8";

export function SiteFooter() {
  return (
    <footer className="border-t border-border">
      <div className={`${container} flex flex-col gap-3 py-8 text-sm text-secondary md:flex-row md:items-center md:justify-between`}>
        <div className="flex items-center gap-2"><Logo className="size-4" /><span>synapse</span><span className="text-muted-foreground">· Early spike</span></div>
        <div className="flex flex-wrap gap-4">
          <Link href="/docs/" className="hover:text-foreground">Docs</Link>
          <Link href="/docs/roadmap/" className="hover:text-foreground">Roadmap</Link>
          <a href="https://github.com/actionplatform/synapse" target="_blank" rel="noopener noreferrer" className="hover:text-foreground">GitHub</a>
        </div>
      </div>
    </footer>
  );
}
