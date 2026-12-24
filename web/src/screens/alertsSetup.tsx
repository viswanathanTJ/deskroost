// Guided setup of a channel: numbered steps with one action each.

import { type ReactNode, useEffect, useRef, useState } from "react";
import { type AlertsView, allowBrowser, browserProblem, call, change, type Kind, NAME, type Previews, randomTopic, turnBrowserOn } from "../alerts";
import { Dialog, DialogHead, Icon, StateMark, toast } from "../ui";

const ABOUT: Record<Kind, string> = {
  telegram: "Alerts and read-only commands in a private chat with your own bot.",
  discord: "Alerts in a channel of your server.",
  ntfy: "Push messages through an ntfy server, with the ntfy phone app.",
  email: "Alerts as plain emails.",
  webhook: "A JSON message to your own address, for anything else.",
  browser: "Notifications on this phone or PC, even when DeskRoost is closed. Encrypted on the way.",
};

interface Step {
  title: string;
  /** What a finished step shows. */
  done?: string;
  body: ReactNode;
}
interface Chat {
  id: number;
  name: string;
}

export function Setup(p: {
  kind: Kind | null;
  /** Replaces what is saved. */
  edit: boolean;
  view: AlertsView;
  onClose(): void;
  onSaved(kind: Kind): void;
}) {
  const [kind, setKind] = useState(p.kind);
  const close = () => {
    if (kind) void call("/setup/cancel", { kind });
    p.onClose();
  };
  const title = !kind ? "Add a channel" : p.edit ? `Change ${NAME[kind]}` : kind === "browser" ? "Notifications in this browser" : `Add ${NAME[kind]}`;
  return (
    <Dialog label={title} className="wide" onClose={close}>
      <DialogHead title={title} onClose={close} />
      {kind ? (
        <Steps
          key={kind}
          kind={kind}
          edit={p.edit}
          view={p.view}
          onSaved={() => p.onSaved(kind)}
          onCancel={close}
          onBack={
            p.kind
              ? undefined
              : () => {
                  void call("/setup/cancel", { kind });
                  setKind(null);
                }
          }
        />
      ) : (
        <div className="db">
          <p className="fg2">Where should alerts go?</p>
          <div className="list" data-menu>
            {p.view.channels.map((c) => (
              <button className="li" key={c.kind} onClick={() => setKind(c.kind)}>
                <span className="two">
                  <span>{NAME[c.kind]}</span>
                  <small>{ABOUT[c.kind]}</small>
                </span>
                {c.state !== "off" && <span className="badge idle">set up, change it</span>}
                <Icon name="chevr" className="mut" />
              </button>
            ))}
          </div>
        </div>
      )}
    </Dialog>
  );
}

function Steps(p: {
  kind: Kind;
  edit: boolean;
  view: AlertsView;
  onSaved(): void;
  onCancel(): void;
  onBack?: () => void;
}) {
  const { kind } = p;
  const saved = p.view.channels.find((c) => c.kind === kind);
  const field = (name: string) => saved?.fields.find((f) => f.name === name)?.value ?? "";
  // "Make a bot" and "Make a webhook" are done when only the secret is replaced.
  const [step, setStep] = useState(p.edit && (kind === "telegram" || kind === "discord") ? 1 : 0);
  const [values, setValues] = useState<Record<string, string>>({
    server: kind === "email" ? field("Server") : "https://ntfy.sh",
    port: field("Port") || "587",
    user: field("User"),
    to: field("Send to"),
  });
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [about, setAbout] = useState("");
  const [tested, setTested] = useState(false);
  const v = (key: string) => values[key] ?? "";
  const next = (by = 1) => {
    setError(null);
    setStep((s) => s + by);
  };
  const during = async <T,>(work: () => Promise<T>) => {
    setBusy(true);
    setError(null);
    try {
      return await work();
    } finally {
      setBusy(false);
    }
  };
  /** Sends what was entered to be checked, and goes on when it is right. */
  const check = (body: Record<string, unknown>) =>
    during(async () => {
      const r = await call<{ about: string; chat: Chat | null }>("/setup", { kind, ...body });
      if (!r.ok) {
        setError(r.why);
        return;
      }
      setAbout(r.value.about);
      // The same bot as before knows its chat.
      next(kind === "telegram" && r.value.chat ? 2 : 1);
    });
  const input = (key: string, label: string, more: React.InputHTMLAttributes<HTMLInputElement> = {}) => (
    <label className="frm">
      <span>{label}</span>
      <input
        className="inp"
        autoComplete="off"
        spellCheck={false}
        value={v(key)}
        onChange={(e) => {
          const { value } = e.target;
          setValues((all) => ({ ...all, [key]: value }));
        }}
        {...more}
      />
    </label>
  );
  const problem = error && (
    <p className="note err" role="alert">
      <Icon name="warn" />
      {error}
    </p>
  );
  const form = (fields: ReactNode, body: () => Record<string, unknown>, button = "Check") => (
    <form
      className="alerts-form"
      onSubmit={(e) => {
        e.preventDefault();
        void check(body());
      }}
    >
      {fields}
      {problem}
      <button className="btn pri" disabled={busy}>
        {busy ? "Checking…" : button}
      </button>
    </form>
  );
  const ack = (text: ReactNode) => (
    <>
      <p className="fg2">{text}</p>
      <button className="btn pri" onClick={() => next()}>
        Done, next
      </button>
    </>
  );
  const save = () =>
    during(async () => {
      const why = await change("/setup/save", { kind });
      if (why) {
        setError(why);
        return;
      }
      toast(kind === "browser" ? "Notifications are on in this browser." : `${NAME[kind]} is connected.`, "ok");
      p.onSaved();
    });
  const test: Step = {
    title: "Send a test",
    body: tested ? (
      <>
        <p className="note ok">
          <Icon name="check" />
          {NAME[kind]} accepted the test. Check that it arrived.
        </p>
        {problem}
        <div className="row wrap">
          <button className="btn pri" disabled={busy} onClick={() => void save()}>
            Save channel
          </button>
          <button className="btn" disabled={busy} onClick={() => setTested(false)}>
            It did not arrive
          </button>
        </div>
      </>
    ) : (
      <>
        {problem}
        <button
          className="btn pri"
          disabled={busy}
          onClick={() =>
            void during(async () => {
              const r = await call("/setup/test", { kind });
              if (r.ok) setTested(true);
              else setError(r.why);
            })
          }
        >
          {busy ? "Sending…" : "Send test"}
        </button>
      </>
    ),
  };
  const steps: Record<Kind, () => Step[]> = {
    telegram: () => [
      {
        title: "Create your bot",
        body: ack(
          <>
            In Telegram open <b>@BotFather</b> and send <code>/newbot</code>. Give the bot any name.
          </>,
        ),
      },
      {
        title: "Paste the token",
        done: `${about} · hidden after saving`,
        body: form(
          <>
            <p className="fg2">BotFather answers with a token. Copy it and paste it here.</p>
            {input("token", "Bot token", { type: "password", placeholder: "0000000000:AA…" })}
          </>,
          () => ({ token: v("token") }),
        ),
      },
      {
        title: "Press Start in your new bot",
        done: "Chat confirmed",
        body: <WaitForStart bot={about} onFound={() => next()} />,
      },
      test,
    ],
    discord: () => [
      {
        title: "Make a webhook",
        body: ack(
          <>
            In Discord open <b>Server settings › Integrations › Webhooks › New webhook</b>. Pick the channel, then{" "}
            <b>Copy webhook URL</b>.
          </>,
        ),
      },
      {
        title: "Paste the webhook URL",
        done: `Webhook ${about} · hidden after saving`,
        body: form(input("url", "Webhook URL", { type: "password", placeholder: "https://discord.com/api/webhooks/…" }), () => ({
          url: v("url"),
        })),
      },
      test,
    ],
    ntfy: () => [
      {
        title: "Server and topic",
        body: form(
          <>
            <p className="fg2">Anyone who knows the topic can read your alerts, so use one that is hard to guess.</p>
            {input("server", "Server", { inputMode: "url" })}
            {input("topic", "Topic")}
            <button type="button" className="btn sm" onClick={() => setValues((all) => ({ ...all, topic: randomTopic() }))}>
              Make a random topic
            </button>
          </>,
          () => ({ server: v("server"), topic: v("topic") }),
        ),
      },
      {
        title: "Subscribe on your phone",
        body: (
          <>
            <p className="fg2">
              In the ntfy app choose <b>Subscribe to topic</b> and enter this. It is hidden after saving.
            </p>
            <dl className="kv alerts-topic">
              <dt>Server</dt>
              <dd>{v("server")}</dd>
              <dt>Topic</dt>
              <dd>{v("topic")}</dd>
            </dl>
            <div className="row wrap">
              <button className="btn pri" onClick={() => next()}>
                Done, next
              </button>
              <button
                className="btn"
                onClick={() =>
                  void navigator.clipboard.writeText(v("topic").trim()).then(
                    () => toast("Topic copied.", "ok"),
                    () => toast("The browser did not allow copying.", "err"),
                  )
                }
              >
                Copy topic
              </button>
            </div>
          </>
        ),
      },
      test,
    ],
    email: () => [
      {
        title: "Mail account and address",
        done: `To ${v("to")}`,
        body: form(
          <>
            <p className="fg2">Use an app password, not your normal password. The connection is always encrypted.</p>
            {input("server", "Server", { placeholder: "smtp.example.com" })}
            {input("port", "Port", { inputMode: "numeric" })}
            {input("user", "User", { placeholder: "alerts@example.com" })}
            {input("password", "App password", { type: "password", placeholder: p.edit ? "leave empty to keep the saved one" : "" })}
            {input("to", "Send to", { type: "email", placeholder: "you@example.com" })}
          </>,
          () => ({
            server: v("server"),
            // 0 is refused with a sentence about ports.
            port: /^\d{1,5}$/.test(v("port").trim()) && Number(v("port")) < 65536 ? Number(v("port")) : 0,
            user: v("user"),
            password: v("password"),
            to: v("to"),
          }),
        ),
      },
      test,
    ],
    webhook: () => [
      {
        title: "Address",
        done: "Hidden after saving",
        body: form(
          <>
            <p className="fg2">DeskRoost sends one POST for each alert. It may be an address in your own network.</p>
            {input("url", "URL", { inputMode: "url", placeholder: "https://hooks.example/devsharp" })}
          </>,
          () => ({ url: v("url"), signing: "" }),
        ),
      },
      {
        title: "What is sent",
        body: form(
          <>
            <Sample />
            {input("signing", "Signing secret (optional)", { type: "password" })}
            <p className="fg2 s2">
              With a secret, the header <code>X-DeskRoost-Signature</code> carries <code>sha256=</code> and the HMAC-SHA256 of the
              body.
            </p>
          </>,
          () => ({ url: v("url"), signing: v("signing") }),
          "Next",
        ),
      },
      test,
    ],
    browser: () => [
      {
        title: "Allow notifications",
        body: (
          <>
            <p className="fg2">
              The browser asks once. Choose <b>Allow</b>, then a first notification appears. On a phone they
              arrive even when the browser is closed.
            </p>
            {error ? problem : browserProblem() && (
              <p className="note warn">
                <Icon name="warn" />
                {browserProblem()}
              </p>
            )}
            <button
              className="btn pri"
              disabled={busy || !!browserProblem()}
              onClick={() =>
                void during(async () => {
                  const why = (await allowBrowser()) ?? (await turnBrowserOn());
                  if (why) setError(why);
                  else await check({}).then(save);
                })
              }
            >
              Turn on
            </button>
          </>
        ),
      },
    ],
  };
  const list = steps[kind]();
  const now = useRef<HTMLLIElement>(null);
  useEffect(() => {
    // The keyboard goes on where the step is.
    now.current?.querySelector<HTMLElement>("input,button")?.focus();
  }, [step, tested]);
  return (
    <>
      <div className="db">
        <ol className="wz">
          {list.map((s, i) => (
            <li
              key={s.title}
              ref={i === step ? now : undefined}
              className={`wzs ${i < step ? "done" : i === step ? "now" : ""}`}
              aria-current={i === step ? "step" : undefined}
            >
              <span className="wzn" aria-hidden="true">
                {i < step ? <Icon name="check" /> : i + 1}
              </span>
              <div>
                <b>{s.title}</b> <span className="sr">{i < step ? "done" : i === step ? "current step" : "not started"}</span>
                {i < step && s.done && <small className="mut alerts-done">{s.done}</small>}
                {i === step && <div className="wzb">{s.body}</div>}
              </div>
            </li>
          ))}
        </ol>
      </div>
      <div className="df">
        {p.onBack && (
          <button className="btn" onClick={p.onBack}>
            Back
          </button>
        )}
        <span className="grow" />
        <button className="btn" onClick={p.onCancel}>
          Cancel
        </button>
      </div>
    </>
  );
}

function WaitForStart({ bot, onFound }: { bot: string; onFound(): void }) {
  const [chat, setChat] = useState<Chat | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [round, setRound] = useState(0);
  const [asked, setAsked] = useState(0);
  useEffect(() => {
    let on = true;
    const wait = async () => {
      while (on) {
        const r = await call<{ chat: Chat | null }>("/setup/find", {});
        if (!on) return;
        if (!r.ok) {
          setError(r.why);
          return;
        }
        if (r.value.chat) {
          setChat(r.value.chat);
          return;
        }
        setAsked((n) => n + 1);
        // The hub waits some seconds for a message. This keeps a fast "nothing" from becoming a flood.
        await new Promise((done) => setTimeout(done, 1000));
      }
    };
    void wait();
    return () => {
      on = false;
    };
  }, [round]);
  const again = () => {
    setChat(null);
    setError(null);
    setRound((n) => n + 1);
  };
  if (chat) {
    return (
      <>
        <p className="note ok">
          <Icon name="check" />
          <span>
            Found a message from <b>{chat.name}</b>. Is that you?
          </span>
        </p>
        {error && <p className="c-red">{error}</p>}
        <div className="row wrap">
          <button
            className="btn pri"
            onClick={async () => {
              const r = await call("/setup/confirm", chat);
              if (r.ok) onFound();
              else setError(r.why);
            }}
          >
            Yes, use this chat
          </button>
          <button className="btn" onClick={again}>
            No, look again
          </button>
        </div>
      </>
    );
  }
  return (
    <>
      <p className="fg2">
        Open <b>{bot}</b> in Telegram and press <b>Start</b>. Only the chat you confirm here gets alerts.
      </p>
      {error ? (
        <>
          <p className="note err" role="alert">
            <Icon name="warn" />
            {error}
          </p>
          <button className="btn" onClick={again}>
            Try again
          </button>
        </>
      ) : (
        <span className="row fg2" role="status">
          <StateMark state="running" label={false} />
          {asked > 1 ? "No message received yet. Still waiting…" : "Waiting for your message…"}
        </span>
      )}
    </>
  );
}

function Sample() {
  const [text, setText] = useState("");
  useEffect(() => {
    void call<Previews>("/preview").then((r) => setText(r.ok ? JSON.stringify(r.value.webhook, null, 2) : r.why));
  }, []);
  return (
    <pre className="code" tabIndex={0} aria-label="Sample of the message">
      {text}
    </pre>
  );
}
