import type { ReactNode } from "react";

function Input({ label, value }: { label: string; value: ReactNode }) {
  return (
    <div className="mt-4">
      <p className="text-[#A3A3A3]">{label}</p>
      <p className="flex min-h-10 items-center border-b border-[#A3A3A3]/50">{value}</p>
    </div>
  );
}

function Rule({ label, on }: { label: string; on?: boolean }) {
  return (
    <div className="flex min-h-12 items-center justify-between gap-3">
      <span>{label}</span>

      <span className={`relative h-3.5 w-9 shrink-0 rounded-full ${on ? "bg-[#4ADE80]/50" : "bg-white/25"}`}>
        <span className={`absolute -top-[3px] size-5 rounded-full ${on ? "right-0 bg-[#4ADE80]" : "left-0 bg-[#d4d4d4]"}`} />
      </span>
    </div>
  );
}

export function AndroidMock() {
  return (
    <div className="mx-auto w-full max-w-[320px] rounded-[36px] border-[6px] border-border-strong bg-[#0A0A0A] p-1">
      <div className="mx-auto mb-1 mt-2 size-2.5 rounded-full bg-border-strong" />

      <div className="p-5 text-sm text-white">
        <p className="text-2xl">Synapse</p>
        <p className="mt-4 text-[#A3A3A3]">This phone runs WebAssembly tasks of the cluster you join. A task cannot use the network, your files or a shell.</p>
        <p className="mt-4 text-base text-[#4ADE80]">Running 1 tasks. 12 completed, 0 failed. </p>
        <p className="mt-2 flex min-h-12 items-center justify-center rounded bg-[#3a3a3a] font-medium uppercase tracking-wide">Stop</p>

        <Input label="Server address" value="http://192.168.0.10:7878" />
        <Input label="Join token" value="••••••••••••••••" />
        <Input label="Name of this phone" value="spare-phone" />
        <Input label="Tasks at once" value="1" />
        <Input label="Memory to share, in MB" value="512" />

        <p className="mb-1 mt-6 text-lg">Work only when</p>
        <Rule label="Charging" on />
        <Rule label="On Wi-Fi or Ethernet" on />
        <Rule label="The screen is off" />
      </div>
    </div>
  );
}
