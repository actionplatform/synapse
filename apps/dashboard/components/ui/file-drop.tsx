import { Upload } from "lucide-react";
import { useState, type DragEvent } from "react";

import { cn } from "@/lib/utils";

const size = (bytes: number) => (bytes < 1024 * 1024 ? `${Math.ceil(bytes / 1024)} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`);

export function FileDrop({ name, label, hint, accept, multiple }: { name: string; label: string; hint: string; accept?: string; multiple?: boolean }) {
  const [files, setFiles] = useState<File[]>([]);
  const [over, setOver] = useState(false);

  const total = files.reduce((sum, file) => sum + file.size, 0);
  const summary = files.length > 1 ? `${files.length} files · ${size(total)}` : files.length ? `${files[0].name} · ${size(total)}` : hint;

  const drag = (active: boolean) => (event: DragEvent) => {
    event.preventDefault();
    setOver(active);
  };

  return (
    <div className="text-sm">
      <span className="mb-1 block text-xs text-secondary">{label}</span>

      <label
        onDragOver={drag(true)}
        onDragLeave={drag(false)}
        onDrop={drag(false)}
        className={cn(
          "relative flex min-h-24 cursor-pointer flex-col items-center justify-center gap-1.5 rounded-lg border border-dashed px-4 py-4 text-center transition-colors focus-within:border-foreground hover:border-border-hover hover:bg-surface-hover",
          over ? "border-foreground bg-surface-hover" : "border-border",
        )}
      >
        <Upload className="size-5 text-secondary" strokeWidth={1.5} aria-hidden />
        <span className={files.length ? "font-medium" : "text-secondary"}>{summary}</span>

        <input
          type="file"
          name={name}
          accept={accept}
          multiple={multiple}
          required
          onChange={(event) => setFiles([...(event.target.files ?? [])])}
          onDrop={() => setOver(false)}
          className="absolute inset-0 cursor-pointer opacity-0"
        />
      </label>
    </div>
  );
}
