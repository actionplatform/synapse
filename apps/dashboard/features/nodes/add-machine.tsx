import { useEffect, useState } from "react";

import { Dialog } from "@/components/ui/dialog";
import { Snippet } from "@/components/ui/snippet";
import { api } from "@/lib/api";

const INSTALL = "cargo install --locked --git https://github.com/actionplatform/synapse synapse-cli";

interface Target {
  servers: string[];
  join: string;
}

async function load(): Promise<Target> {
  const [config, cluster] = await Promise.all([fetch("/config").then((response) => response.json()), api.cluster()]);

  return { servers: config.servers ?? [config.server], join: cluster.join_token };
}

export function AddMachine({ open, onClose }: { open: boolean; onClose: () => void }) {
  const [target, setTarget] = useState<Target | null>(null);
  const [shell, setShell] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    if (!open) {
      return;
    }

    setError("");
    load()
      .then(setTarget)
      .catch((failure: Error) => setError(failure.message));
  }, [open]);

  const commands = target?.servers.map((server) => `synapse agent --server ${server} --token ${target.join}${shell ? " --allow-shell" : ""}`);

  return (
    <Dialog open={open} onClose={onClose} title="Add a machine" description="Run these on the computer that will do the work." className="max-w-xl">
      <div className="space-y-4">
        <Snippet label="Install (needs Rust)" text={INSTALL} />

        {commands?.map((command) => (
          <Snippet key={command} label="Agent command" text={command} />
        ))}

        {commands?.length === 0 && (
          <p className="text-sm text-secondary">
            Other machines cannot reach this server. Check that it lets them join and that this machine is on a local network.
          </p>
        )}

        <label className="flex items-start gap-2 text-sm">
          <input type="checkbox" className="mt-1" checked={shell} onChange={(event) => setShell(event.target.checked)} />
          <span>
            Allow shell commands
            <span className="block text-xs text-muted-foreground">
              Needed by Run commands and Workflows. Whoever has the admin token can run any command on that machine.
            </span>
          </span>
        </label>

        {target && <Snippet label="Join token" text={target.join} />}

        <p className="text-xs text-muted-foreground">The join token only adds machines. It cannot read results or send work.</p>

        {error && <p className="text-sm text-status-bad">{error}</p>}
      </div>
    </Dialog>
  );
}
