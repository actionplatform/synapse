import type { ReactNode } from "react";
import { SITE } from "@/lib/docs";
import "./globals.css";

export const metadata = {
  metadataBase: new URL(SITE),
  title: "Synapse",
  description: "Turn every idle machine you own into one private compute cluster. WebAssembly tasks, pull-based agents, one binary.",
};

export default function RootLayout({ children }: { children: ReactNode }) {
  return (
    <html lang="en">
      <body className="min-h-screen">{children}</body>
    </html>
  );
}
