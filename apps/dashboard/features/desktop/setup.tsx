import { useState, type FormEvent } from "react";

import { Logo } from "@/components/logo";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Field, Input } from "@/components/ui/input";
import { desktop, type Machine } from "@/lib/desktop";

type Start = (begin: () => Promise<Machine>) => Promise<void>;

function RunServer({ busy, onStart }: { busy: boolean; onStart: Start }) {
  const [shared, setShared] = useState(false);

  return (
    <Card>
      <CardHeader>
        <CardTitle>Run a server</CardTitle>
      </CardHeader>

      <CardContent className="space-y-4">
        <p className="text-sm text-secondary">Start a cluster on this machine. Jobs are kept in memory while the app is open.</p>

        <label className="flex items-start gap-2 text-sm">
          <input type="checkbox" className="mt-1" checked={shared} onChange={(event) => setShared(event.target.checked)} />
          <span>
            Let other machines on this network join
            <span className="block text-xs text-muted-foreground">The connection is not encrypted. Use it on a network you trust.</span>
          </span>
        </label>

        <Button className="w-full" disabled={busy} onClick={() => onStart(() => desktop.server(shared))}>
          Run a server
        </Button>
      </CardContent>
    </Card>
  );
}

function JoinCluster({ busy, onStart }: { busy: boolean; onStart: Start }) {
  const [address, setAddress] = useState("");
  const [token, setToken] = useState("");

  const submit = (event: FormEvent) => {
    event.preventDefault();
    onStart(() => desktop.join(address, token));
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle>Join a cluster</CardTitle>
      </CardHeader>

      <CardContent>
        <form onSubmit={submit} className="space-y-4">
          <p className="text-sm text-secondary">Let this machine run tasks of a cluster. Pipelines of the cluster run on this computer with your user's permissions and no sandbox.</p>

          <Field label="Server address">
            <Input size="lg" required placeholder="http://192.168.0.10:7878" value={address} onChange={(event) => setAddress(event.target.value)} />
          </Field>

          <Field label="Token" hint="The join token only adds this machine. The admin token also opens the nodes and jobs.">
            <Input size="lg" type="password" required value={token} onChange={(event) => setToken(event.target.value)} />
          </Field>

          <Button type="submit" className="w-full" disabled={busy}>
            Join a cluster
          </Button>
        </form>
      </CardContent>
    </Card>
  );
}

export function Setup({ error, onStart }: { error: string; onStart: Start }) {
  const [busy, setBusy] = useState(false);

  const start: Start = async (begin) => {
    setBusy(true);
    await onStart(begin);
    setBusy(false);
  };

  return (
    <main className="flex min-h-screen items-center justify-center p-6">
      <div className="w-full max-w-3xl space-y-4">
        <h1 className="flex items-center gap-2 font-semibold">
          <Logo /> synapse
        </h1>

        {error && (
          <div role="alert" className="rounded-md border border-foreground px-3 py-2 text-sm text-foreground">
            {error}
          </div>
        )}

        <div className="grid items-start gap-4 md:grid-cols-2">
          <RunServer busy={busy} onStart={start} />
          <JoinCluster busy={busy} onStart={start} />
        </div>
      </div>
    </main>
  );
}
