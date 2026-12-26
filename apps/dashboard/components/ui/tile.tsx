import type { ReactNode } from "react";

export function Tile({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-1.5 rounded-lg border border-border bg-surface px-4 py-3.5">
      <span className="text-xs tracking-wide text-secondary uppercase">{label}</span>
      <span className="text-[28px] leading-8 font-semibold tabular-nums">{children}</span>
    </div>
  );
}

export function Of({ value, total }: { value: number; total: number }) {
  return (
    <>
      {value} <span className="text-sm font-normal text-secondary">of {total}</span>
    </>
  );
}
