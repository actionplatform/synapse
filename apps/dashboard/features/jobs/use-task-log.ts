import { useEffect, useState } from "react";

import { api } from "@/lib/api";

const INTERVAL = 1500;

export function useTaskLog(task: number, status: string, open: boolean) {
  const [log, setLog] = useState<string | null>(null);
  const [failure, setFailure] = useState("");

  useEffect(() => {
    if (!open) {
      setLog(null);
      setFailure("");

      return;
    }

    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;

    const load = async () => {
      try {
        const text = await api.log(task);

        if (stopped) {
          return;
        }

        setLog(text);
        setFailure("");
      } catch (reason) {
        if (stopped) {
          return;
        }

        setFailure((reason as Error).message);
      }

      if (status === "running") {
        timer = setTimeout(load, INTERVAL);
      }
    };

    load();

    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [task, status, open]);

  return { log, failure };
}
