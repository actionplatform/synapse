"use client";

import { ArrowUpRight, Download } from "lucide-react";
import { useEffect, useState } from "react";
import { button } from "@/components/ui/button";
import { REPO } from "@/lib/docs";

const RELEASES = `${REPO}/releases`;
const LATEST = "https://api.github.com/repos/actionplatform/synapse/releases/latest";

const PLATFORMS = [
  { system: "Windows", files: [{ name: "Synapse-Setup.exe", label: "Installer" }, { name: "synapse-windows-x86_64.zip", label: "x86_64 zip" }] },
  { system: "macOS", files: [{ name: "synapse-macos-aarch64.tar.gz", label: "Apple silicon" }, { name: "synapse-macos-x86_64.tar.gz", label: "Intel" }] },
  { system: "Linux", files: [{ name: "synapse-linux-x86_64.tar.gz", label: "x86_64" }, { name: "synapse-linux-aarch64.tar.gz", label: "ARM64" }] },
];

type Release = { tag: string; assets: Record<string, string> };
type Payload = { tag_name: string; assets: { name: string; browser_download_url: string }[] };

export function Downloads() {
  const [release, setRelease] = useState<Release | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    const controller = new AbortController();

    async function load() {
      try {
        const response = await fetch(LATEST, { signal: controller.signal, headers: { Accept: "application/vnd.github+json" } });

        if (!response.ok) throw new Error(`${response.status}`);

        const payload = (await response.json()) as Payload;

        setRelease({ tag: payload.tag_name, assets: Object.fromEntries(payload.assets.map((asset) => [asset.name, asset.browser_download_url])) });
      } catch {
        if (!controller.signal.aborted) setFailed(true);
      }
    }

    load();

    return () => controller.abort();
  }, []);

  const platforms = PLATFORMS.map((platform) => ({ ...platform, files: platform.files.filter((file) => release?.assets[file.name]) })).filter((platform) => platform.files.length > 0);

  return (
    <div>
      <p role="status" className="min-h-6 font-mono text-sm text-secondary">
        {release ? <>Latest release <span className="text-accent">{release.tag}</span></> : failed ? "The latest release could not be loaded." : ""}
      </p>
      {platforms.length > 0 && (
        <ul className="mt-6 grid overflow-hidden rounded-[10px] border border-border md:grid-flow-col md:auto-cols-fr">
          {platforms.map((platform) => (
            <li key={platform.system} className="border-border p-6 max-md:[&:not(:first-child)]:border-t md:[&:not(:first-child)]:border-l lg:p-8">
              <h3 className="feature-title">{platform.system}</h3>
              <div className="mt-5 flex flex-col gap-3">
                {platform.files.map((file) => (
                  <a key={file.name} href={release?.assets[file.name]} className={button({ variant: "outline", size: "xl" })}>
                    <Download aria-hidden className="size-4" /> {file.label}<span className="sr-only"> for {platform.system}</span>
                  </a>
                ))}
              </div>
            </li>
          ))}
        </ul>
      )}
      <a href={release ? `${RELEASES}/latest` : RELEASES} target="_blank" rel="noopener noreferrer" className="mt-5 inline-flex min-h-11 items-center gap-1 rounded-md text-secondary transition-colors duration-200 hover:text-foreground focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-foreground">
        All releases on GitHub <ArrowUpRight aria-hidden className="size-4" strokeWidth={1.75} />
      </a>
    </div>
  );
}
