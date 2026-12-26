import { useState, type FormEvent } from "react";

import { Logo } from "@/components/logo";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { Field, Input } from "@/components/ui/input";

export function Login({ error, onLogin }: { error: string; onLogin: (value: string) => void }) {
  const [value, setValue] = useState("");

  const submit = (event: FormEvent) => {
    event.preventDefault();
    onLogin(value.trim());
  };

  return (
    <div className="flex min-h-screen items-center justify-center p-6">
      <Card className="w-full max-w-sm">
        <CardContent className="space-y-4">
          <div className="flex items-center gap-2 font-semibold">
            <Logo /> synapse
          </div>

          <form onSubmit={submit} className="space-y-3">
            <Field label="Server token">
              <Input size="lg" type="password" required autoFocus value={value} onChange={(event) => setValue(event.target.value)} />
            </Field>

            {error && <div className="rounded-md border border-foreground px-3 py-2 text-sm text-foreground">{error}</div>}

            <Button type="submit" className="w-full">
              Sign in
            </Button>
          </form>
        </CardContent>
      </Card>
    </div>
  );
}
