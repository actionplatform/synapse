import { Geist, Geist_Mono } from "next/font/google";
import type { ReactNode } from "react";
import { SITE } from "@/lib/docs";
import "./globals.css";

const sans = Geist({ subsets: ["latin"], variable: "--font-geist-sans" });
const mono = Geist_Mono({ subsets: ["latin"], variable: "--font-geist-mono" });

export const metadata = {
  metadataBase: new URL(SITE),
  title: "Synapse: private compute cluster on machines you already own",
  description: "Open source distributed processing on your own idle machines. Shell, Docker and WebAssembly tasks, workflows and a web dashboard, on your own server.",
  openGraph: {
    type: "website",
    siteName: "Synapse",
    title: "Synapse: private compute cluster on machines you already own",
    description: "Open source distributed processing on your own idle machines. Your server, your tokens.",
  },
  twitter: { card: "summary" },
};

export default function RootLayout({ children }: { children: ReactNode }) {
  return (
    <html lang="en" className={`${sans.variable} ${mono.variable}`}>
      <body className="min-h-screen">{children}</body>
    </html>
  );
}
