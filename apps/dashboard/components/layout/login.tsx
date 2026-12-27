import { useState, type FormEvent } from "react";

import { Logo } from "@/components/logo";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { Field, Input } from "@/components/ui/input";
import { Snippet } from "@/components/ui/snippet";
import { createToken, tokenProblem } from "@/lib/token";

const SITE = "https://actionplatform.github.io/synapse";

function Legal() {
  const link = "underline underline-offset-2 hover:text-foreground";

  return (
    <p className="text-center text-xs text-muted-foreground">
      <a href={`${SITE}/privacy/`} target="_blank" rel="noopener noreferrer" className={link}>
        Privacy Policy
      </a>
      {" · "}
      <a href={`${SITE}/terms/`} target="_blank" rel="noopener noreferrer" className={link}>
        Terms of Use
      </a>
    </p>
  );
}

function SignIn({ error, onLogin, onCreate }: { error: string; onLogin: (value: string) => void; onCreate: () => void }) {
  const [value, setValue] = useState("");
  const [problem, setProblem] = useState("");

  const submit = (event: FormEvent) => {
    event.preventDefault();

    const token = value.trim();
    const found = tokenProblem(token);

    setProblem(found);

    if (!found) {
      onLogin(token);
    }
  };

  const message = problem || error;

  return (
    <>
      <form onSubmit={submit} className="space-y-3">
        <Field label="Admin token">
          <Input size="lg" type="password" required autoFocus value={value} onChange={(event) => setValue(event.target.value)} />
        </Field>

        {message && (
          <div role="alert" className="rounded-md border border-foreground px-3 py-2 text-sm text-foreground">
            {message}
          </div>
        )}

        <Button type="submit" className="w-full">
          Sign in
        </Button>
      </form>

      <div className="space-y-3 border-t border-border-subtle pt-4">
        <p className="text-sm text-secondary">No cluster yet? Create one here. It needs no account.</p>

        <Button variant="outline" className="w-full" onClick={onCreate}>
          Create a cluster
        </Button>
      </div>
    </>
  );
}

function Created({ token, onLogin, onBack }: { token: string; onLogin: (value: string) => void; onBack: () => void }) {
  const [saved, setSaved] = useState(false);

  return (
    <div className="space-y-4">
      <div>
        <h1 className="text-base font-semibold">Save your admin token</h1>
        <p className="mt-1 text-sm text-secondary">
          This is the only key to your cluster and it is shown once. Nobody can recover it. Keep it in a password manager and do not share it.
        </p>
      </div>

      <Snippet label="Admin token" text={token} />

      <label className="flex items-center gap-2 text-sm">
        <input type="checkbox" checked={saved} onChange={(event) => setSaved(event.target.checked)} />I saved the token
      </label>

      <div className="flex gap-2">
        <Button variant="outline" onClick={onBack}>
          Back
        </Button>

        <Button className="flex-1" disabled={!saved} onClick={() => onLogin(token)}>
          Open my cluster
        </Button>
      </div>
    </div>
  );
}

export function Login({ error, onLogin }: { error: string; onLogin: (value: string) => void }) {
  const [created, setCreated] = useState("");

  return (
    <div className="flex min-h-screen items-center justify-center p-6">
      <Card className="w-full max-w-sm">
        <CardContent className="space-y-4">
          <div className="flex items-center gap-2 font-semibold">
            <Logo /> synapse
          </div>

          {created ? (
            <Created token={created} onLogin={onLogin} onBack={() => setCreated("")} />
          ) : (
            <SignIn error={error} onLogin={onLogin} onCreate={() => setCreated(createToken())} />
          )}

          <Legal />
        </CardContent>
      </Card>
    </div>
  );
}
