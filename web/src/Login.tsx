import { type SubmitEvent, useState } from "react";
import { api } from "./hub";
import { checkSession } from "./state";

const PROBLEMS: Record<string, string> = {
  wrong_password: "That password is not right.",
  wrong_or_expired_code: "That code is not right or has expired. Run deskroost setup-code for a new one.",
  password_too_short: "Use at least 12 characters.",
  setup_required: "This hub has no password yet. Reload the page to set one.",
  wrong_origin: "The hub does not accept this address. Add it to origins in ~/.config/deskroost/config.toml.",
};

export function Login({ setup }: { setup: boolean }) {
  const [problem, setProblem] = useState("");
  const [busy, setBusy] = useState(false);
  async function submit(e: SubmitEvent<HTMLFormElement>) {
    e.preventDefault();
    const form = new FormData(e.currentTarget);
    const password = String(form.get("password"));
    if (setup && password !== form.get("again")) return setProblem("The two passwords differ.");
    setBusy(true);
    setProblem("");
    try {
      const r = await api<{ error?: string }>(
        setup ? "/api/setup" : "/api/login",
        setup ? { code: String(form.get("code")).trim(), password } : { password },
      );
      if (r.status < 300) return await checkSession();
      if (r.status === 429) setProblem(`Too many tries. Wait ${r.retryAfter ?? 30} seconds.`);
      else setProblem(PROBLEMS[r.body?.error ?? ""] ?? `The hub said no: ${r.body?.error ?? r.status}`);
    } catch {
      setProblem("The hub cannot be reached.");
    } finally {
      setBusy(false);
    }
  }
  return (
    <main className="login">
      <form className="panel" onSubmit={(e) => void submit(e)}>
        <h1 className="brandname">
          Desk<i>Roost</i>
        </h1>
        {setup && (
          <>
            <p className="fg2">
              Run <code className="mono">deskroost setup-code</code> on the hub PC and enter the code it shows.
            </p>
            <label>
              One-time code
              <input className="inp mono" name="code" required autoFocus autoComplete="off" />
            </label>
          </>
        )}
        <label>
          {setup ? "New password, at least 12 characters" : "Password"}
          <input
            className="inp"
            name="password"
            type="password"
            required
            minLength={setup ? 12 : 1}
            autoFocus={!setup}
            autoComplete={setup ? "new-password" : "current-password"}
          />
        </label>
        {setup && (
          <label>
            The same password again
            <input className="inp" name="again" type="password" required autoComplete="new-password" />
          </label>
        )}
        {problem && (
          <p className="note err" role="alert">
            {problem}
          </p>
        )}
        <button className="btn pri" disabled={busy}>
          {setup ? "Set password" : "Log in"}
        </button>
      </form>
    </main>
  );
}
