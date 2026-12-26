import { Download } from "lucide-react";
import { useState } from "react";

import { Button } from "@/components/ui/button";
import { LogBox } from "@/components/ui/copy-button";
import { StatusBadge } from "@/components/ui/status-badge";
import { Td, Tr } from "@/components/ui/table";
import { api, type Task } from "@/lib/api";

import { useTaskLog } from "./use-task-log";

export function TaskRow({ task }: { task: Task }) {
  const [open, setOpen] = useState(false);
  const [error, setError] = useState("");

  const running = task.status === "running";
  const { log, failure } = useTaskLog(task.task_id, task.status, open);

  const report = (action: Promise<unknown>) => {
    setError("");
    action.catch((failure: Error) => setError(failure.message));
  };

  const hasLog = running || task.log || task.outputs.includes("output.log");
  const files = task.outputs.filter((name) => name !== "output.log");

  return (
    <>
      <Tr>
        <Td className="font-mono text-muted-foreground">#{task.task_id}</Td>
        <Td>
          <StatusBadge value={task.status} />
        </Td>
        <Td className="text-ellipsis">{task.agent ?? "-"}</Td>
        <Td numeric hideBelow="sm">
          {task.elapsed_ms == null ? "-" : `${task.elapsed_ms} ms`}
        </Td>
        <Td numeric hideBelow="md">
          {task.attempts}
        </Td>
        <Td align="right">
          {hasLog && (
            <Button size="sm" variant="ghost" onClick={() => setOpen(!open)}>
              {open ? "Close log" : "View log"}
            </Button>
          )}
        </Td>
      </Tr>

      {(open || files.length > 0 || error || task.status === "failed") && (
        <tr>
          <td colSpan={6} className="space-y-2 px-5 py-2">
            {task.status === "failed" && <p className="text-[13px] text-status-bad">{task.outcome}</p>}

            {(error || failure) && <p className="text-[13px] text-status-bad">{error || failure}</p>}

            {files.length > 0 && (
              <div className="flex flex-wrap gap-2">
                {files.map((name) => (
                  <Button size="sm" variant="outline" key={name} onClick={() => report(api.download(task.task_id, name))}>
                    <Download /> {name}
                  </Button>
                ))}
              </div>
            )}

            {open && log !== null && <LogBox text={log || (running ? "(waiting for output)" : "(no output)")} follow={running} />}
          </td>
        </tr>
      )}
    </>
  );
}
