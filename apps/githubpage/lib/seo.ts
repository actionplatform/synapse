import type { Metadata } from "next";

export function pageMetadata(title: string, description: string | undefined, path: string): Metadata {
  return {
    title,
    description,
    alternates: { canonical: path },
    openGraph: { type: "website", siteName: "Synapse", locale: "en_US", url: path, title, description },
    twitter: { card: "summary", title, description },
  };
}
