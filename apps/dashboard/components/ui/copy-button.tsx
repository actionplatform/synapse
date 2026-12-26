"use client";

import { Check, Copy } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";

function copyWithSelection(text: string) {
  const area = document.createElement("textarea");
  const focused = document.activeElement as HTMLElement | null;

  area.value = text;
  area.style.position = "fixed";
  area.style.opacity = "0";
  document.body.append(area);
  area.select();

  const copied = document.execCommand("copy");

  area.remove();
  focused?.focus();

  if (!copied) {
    throw new Error("copy failed");
  }
}

async function copyText(text: string) {
  if (window.isSecureContext) {
    await navigator.clipboard.writeText(text);
  } else {
    copyWithSelection(text);
  }
}

export function CopyButton({ text, label = "Copy", size = "sm" }: { text: string; label?: string; size?: "sm" | "icon" }) {
  const [done, setDone] = useState(false);
  const copy = async () => {
    try { await copyText(text); setDone(true); setTimeout(() => setDone(false), 1500); } catch { setDone(false); }
  };
  if (size === "icon") return <Button size="icon" variant="ghost" aria-label={label} onClick={copy}>{done ? <Check className="size-3.5" strokeWidth={2.5} /> : <Copy className="size-3.5" strokeWidth={1.75} />}</Button>;
  return <Button size="sm" variant="outline" onClick={copy}>{done ? <Check className="size-3.5" strokeWidth={2.5} /> : <Copy className="size-3.5" strokeWidth={1.75} />} {done ? "Copied" : label}</Button>;
}

export function LogBox({ text, className, follow = false }: { text: string; className?: string; follow?: boolean }) {
  const box = useRef<HTMLPreElement>(null);
  const atEnd = useRef(true);

  useLayoutEffect(() => {
    if (follow && atEnd.current && box.current) {
      box.current.scrollTop = box.current.scrollHeight;
    }
  }, [text, follow]);

  const track = () => {
    const { scrollTop, scrollHeight, clientHeight } = box.current!;

    atEnd.current = scrollHeight - scrollTop - clientHeight < 8;
  };

  return (
    <div className={cn("relative rounded-md border border-border-subtle bg-background", className)}>
      <div className="absolute right-1 top-1"><CopyButton text={text} label="Copy log" size="icon" /></div>
      <pre ref={box} onScroll={track} className="max-h-64 overflow-y-auto whitespace-pre-wrap break-words p-3 pr-10 font-mono text-xs leading-5 text-secondary">{text}</pre>
    </div>
  );
}
