import { useEffect, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CheckCircle2, Plus, RefreshCw, Trash2, XCircle } from "lucide-react";
import { api, unwrap, type AiProvider, type ConnectionTest, type IgnoreRule, type MailAccount, type Protocol, type Security, type Settings } from "../api";
import { Button, Field, inputClass, Notice, Section, Toggle, TopBar } from "../components/ui";
import { ago } from "../lib/format";
import { autoScale, currentScale, getScaleChoice, onScaleChange, SCALE_STEPS, setScaleChoice, type ScaleChoice } from "../lib/scale";

export function SettingsPage() {
  return (
    <>
      <TopBar title="Settings" />
      <div className="flex-1 overflow-y-auto px-8 py-6">
        <MailAccountSection />
        <AppSettings />
        <DisplaySection />
      </div>
    </>
  );
}

// ---- display ----

const pct = (n: number) => `${Math.round(n * 100)}%`;

function DisplaySection() {
  const [choice, setChoice] = useState<ScaleChoice>(getScaleChoice);
  const [, redraw] = useState(0);
  useEffect(() => onScaleChange(() => {
    setChoice(getScaleChoice());
    redraw((n) => n + 1);
  }), []);
  return (
    <Section title="Display" hint="Interface size on this computer. Auto makes things a little smaller when the window is small.">
      <Field label="Interface size" hint="Ctrl + and Ctrl - also change it. Ctrl 0 goes back to Auto.">
        <select
          className={`${inputClass} w-56`}
          value={String(choice)}
          onChange={(e) => setScaleChoice(e.target.value === "auto" ? "auto" : Number(e.target.value))}
        >
          <option value="auto">Auto (now {pct(choice === "auto" ? currentScale() : autoScale())})</option>
          {SCALE_STEPS.map((s) => (
            <option key={s} value={String(s)}>
              {pct(s)}
            </option>
          ))}
        </select>
      </Field>
    </Section>
  );
}

// ---- mail account ----

const EMPTY: MailAccount = {
  id: "",
  address: "",
  displayName: "",
  username: "",
  incomingProtocol: "imap",
  incomingHost: "",
  incomingPort: 993,
  incomingSecurity: "tls",
  smtpHost: "",
  smtpPort: 465,
  smtpSecurity: "tls",
  smtpUsername: "",
  acceptAnyCertName: false,
};

type PortKind = Protocol | "smtp";

const DEFAULT_PORT: Record<PortKind, Record<Security, number>> = {
  imap: { tls: 993, starttls: 143, none: 143 },
  pop3: { tls: 995, starttls: 110, none: 110 },
  smtp: { tls: 465, starttls: 587, none: 587 },
};

function MailAccountSection() {
  const qc = useQueryClient();
  const accounts = useQuery({ queryKey: ["accounts"], queryFn: () => unwrap(api.listAccounts()) });
  const current = accounts.data?.[0];
  const [draft, setDraft] = useState<MailAccount | null>(null);
  const [password, setPassword] = useState("");
  const [smtpPassword, setSmtpPassword] = useState("");
  const [separateSmtp, setSeparateSmtp] = useState(false);
  const [test, setTest] = useState<ConnectionTest | null>(null);

  useEffect(() => {
    if (accounts.data && draft === null) {
      const a = current?.account ?? EMPTY;
      setDraft(a);
      setSeparateSmtp(a.smtpUsername !== "");
    }
  }, [accounts.data, current, draft]);

  // What gets saved: the SMTP login name only while the switch is on.
  const outgoing = (): MailAccount => ({ ...draft!, smtpUsername: separateSmtp ? draft!.smtpUsername : "" });

  const refresh = () => qc.invalidateQueries({ queryKey: ["accounts"] });
  const save = useMutation({
    mutationFn: () => unwrap(api.saveAccount(outgoing(), password || null, (separateSmtp && smtpPassword) || null)),
    onSuccess: (a) => {
      setDraft(a);
      setSeparateSmtp(a.smtpUsername !== "");
      setPassword("");
      setSmtpPassword("");
    },
    onSettled: refresh,
  });
  const check = useMutation({
    mutationFn: () => unwrap(api.testAccount(outgoing(), password || null, (separateSmtp && smtpPassword) || null)),
    onMutate: () => setTest(null),
    onSuccess: setTest,
  });
  const remove = useMutation({
    mutationFn: () => unwrap(api.deleteAccount(current!.account.id)),
    onSuccess: () => {
      setDraft(EMPTY);
      setSeparateSmtp(false);
      setTest(null);
    },
    onSettled: () => {
      refresh();
      qc.invalidateQueries({ queryKey: ["messages"] });
      qc.invalidateQueries({ queryKey: ["counts"] });
    },
  });

  if (!draft) return null;
  const set = (patch: Partial<MailAccount>) => setDraft({ ...draft, ...patch });

  // Most self hosted servers use mail.<domain>. Fill it in once.
  const onAddress = (address: string) => {
    const guess = guessFor(address);
    set({
      address,
      incomingHost: draft.incomingHost && draft.incomingHost !== guessFor(draft.address) ? draft.incomingHost : guess,
      smtpHost: draft.smtpHost && draft.smtpHost !== guessFor(draft.address) ? draft.smtpHost : guess,
    });
  };

  const onProtocol = (p: Protocol) =>
    set({ incomingProtocol: p, incomingPort: DEFAULT_PORT[p][draft.incomingSecurity] });

  const busy = save.isPending || check.isPending || remove.isPending;
  const needsPassword = !current?.hasPassword && !password;
  const savedSmtpLogin = current?.account.smtpUsername ?? "";
  const needsSmtpPassword =
    separateSmtp &&
    !smtpPassword &&
    !(current?.hasSmtpPassword && savedSmtpLogin !== "" && savedSmtpLogin === draft.smtpUsername.trim());
  const missingSmtpLogin = separateSmtp && draft.smtpUsername.trim() === "";
  const blocked = busy || needsPassword || needsSmtpPassword || missingSmtpLogin;
  const pop = draft.incomingProtocol === "pop3";
  const unencrypted = draft.incomingSecurity === "none" || draft.smtpSecurity === "none";
  const protocolName = pop ? "POP3" : "IMAP";

  return (
    <Section
      title="Mail account"
      hint="Your company's own mail server. Passwords go into this computer's keychain, never the app database."
    >
      {current && (
        <div className="-mt-1 text-xs text-muted">
          {current.lastError ? (
            <span className="text-danger">Last sync failed: {current.lastError}</span>
          ) : current.lastSyncAt ? (
            <>
              Last synced {ago(current.lastSyncAt)}.{" "}
              {current.account.incomingProtocol === "pop3"
                ? "The app checks for new mail every 3 minutes while it is open."
                : "New mail arrives within seconds while the app is open."}
            </>
          ) : (
            <>Waiting for the first sync.</>
          )}
        </div>
      )}
      <div className="grid grid-cols-2 gap-4">
        <Field label="Email address">
          <input className={inputClass} value={draft.address} onChange={(e) => onAddress(e.target.value)} placeholder="sales@yourcompany.sg" />
        </Field>
        <Field label="Your name" hint="Shown on replies later.">
          <input className={inputClass} value={draft.displayName} onChange={(e) => set({ displayName: e.target.value })} />
        </Field>
        <Field label="Login name" hint="Leave empty to use the email address exactly as typed. Some servers care about capital letters.">
          <input className={inputClass} value={draft.username} onChange={(e) => set({ username: e.target.value })} />
        </Field>
        <Field label="Password">
          <input
            className={inputClass}
            type="password"
            autoComplete="off"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            placeholder={current?.hasPassword ? "Saved. Type to replace." : "Required"}
          />
        </Field>
      </div>

      <div className="grid grid-cols-[110px_1fr_90px_170px] gap-3">
        <Field label="Incoming">
          <select className={inputClass} value={draft.incomingProtocol} onChange={(e) => onProtocol(e.target.value as Protocol)}>
            <option value="imap">IMAP</option>
            <option value="pop3">POP3</option>
          </select>
        </Field>
        <ServerFields
          label={`${protocolName} server`}
          host={draft.incomingHost}
          port={draft.incomingPort}
          security={draft.incomingSecurity}
          onChange={(host, port, security) => set({ incomingHost: host, incomingPort: port, incomingSecurity: security })}
          kind={draft.incomingProtocol}
        />
      </div>
      {pop && (
        <p className="-mt-2 text-xs text-muted">
          POP3 reads the inbox only. The app never deletes mail from the server, so your other devices still see it.
        </p>
      )}

      <div className="grid grid-cols-[1fr_90px_170px] gap-3">
        <ServerFields
          label="Outgoing (SMTP) server"
          host={draft.smtpHost}
          port={draft.smtpPort}
          security={draft.smtpSecurity}
          onChange={(host, port, security) => set({ smtpHost: host, smtpPort: port, smtpSecurity: security })}
          kind="smtp"
        />
      </div>

      <Toggle
        checked={draft.acceptAnyCertName}
        onChange={(acceptAnyCertName) => set({ acceptAnyCertName })}
        label="Accept a certificate for a different server name"
        hint="For shared hosts whose certificate covers their own server name, not yours. The certificate must still be valid and unexpired. Someone on the same network could pretend to be your server with a certificate for another name, so leave this off if you can use the server name the certificate covers."
      />

      <Toggle
        checked={separateSmtp}
        onChange={setSeparateSmtp}
        label="SMTP has its own login"
        hint="Turn on if your host gave you a separate SMTP login name and password, such as an SMTP add on."
      />
      {separateSmtp && (
        <div className="grid grid-cols-2 gap-4">
          <Field label="SMTP login name">
            <input
              className={inputClass}
              value={draft.smtpUsername}
              onChange={(e) => set({ smtpUsername: e.target.value })}
              placeholder="name@smtp.host.net"
            />
          </Field>
          <Field label="SMTP password">
            <input
              className={inputClass}
              type="password"
              autoComplete="off"
              value={smtpPassword}
              onChange={(e) => setSmtpPassword(e.target.value)}
              placeholder={current?.hasSmtpPassword ? "Saved. Type to replace." : "Required"}
            />
          </Field>
        </div>
      )}

      {unencrypted && (
        <Notice kind="error">
          A server is set to no encryption. Your password and mail travel across the network in the clear. Use SSL/TLS whenever the server offers it.
        </Notice>
      )}

      {test && (
        <div className="flex flex-col gap-1 rounded-lg border border-line bg-sunken px-3 py-2 text-xs">
          <Result
            ok={!test.incomingError}
            label={test.incomingError ?? `${protocolName} works. ${test.inboxCount ?? 0} messages in the inbox.`}
          />
          <Result ok={!test.smtpError} label={test.smtpError ?? "SMTP login works. Nothing was sent."} />
        </div>
      )}

      <div className="flex items-center gap-2">
        <Button onClick={() => save.mutate()} disabled={blocked}>
          {save.isPending ? "Saving…" : current ? "Save account" : "Add account"}
        </Button>
        <Button variant="secondary" onClick={() => check.mutate()} disabled={blocked}>
          {check.isPending ? "Testing…" : "Test connection"}
        </Button>
        {current && (
          <Button variant="danger" className="ml-auto" onClick={() => remove.mutate()} disabled={busy}>
            Remove account
          </Button>
        )}
      </div>
      {save.isSuccess && <Notice kind="ok">Saved. Syncing the last 30 days of mail now.</Notice>}
      {save.isError && <Notice kind="error">{save.error.message}</Notice>}
      {check.isError && <Notice kind="error">{check.error.message}</Notice>}
      {remove.isError && <Notice kind="error">{remove.error.message}</Notice>}
    </Section>
  );
}

function guessFor(address: string): string {
  const d = address.split("@")[1];
  return d && d.includes(".") ? `mail.${d.toLowerCase()}` : "";
}

function Result({ ok, label }: { ok: boolean; label: string }) {
  return (
    <div className={`flex items-start gap-1.5 ${ok ? "text-ok" : "text-danger"}`}>
      {ok ? <CheckCircle2 size={13} className="mt-px shrink-0" /> : <XCircle size={13} className="mt-px shrink-0" />}
      <span>{label}</span>
    </div>
  );
}

/** Host, port and security inputs. The parent grid lays them out. */
function ServerFields({
  label,
  host,
  port,
  security,
  onChange,
  kind,
}: {
  label: string;
  host: string;
  port: number;
  security: Security;
  onChange: (host: string, port: number, security: Security) => void;
  kind: PortKind;
}) {
  return (
    <>
      <Field label={label}>
        <input className={inputClass} value={host} onChange={(e) => onChange(e.target.value, port, security)} placeholder="mail.yourcompany.sg" />
      </Field>
      <Field label="Port">
        <input
          className={inputClass}
          type="number"
          min={1}
          max={65535}
          value={port}
          onChange={(e) => onChange(host, Number(e.target.value), security)}
        />
      </Field>
      <Field label="Security">
        <select
          className={inputClass}
          value={security}
          onChange={(e) => {
            const s = e.target.value as Security;
            onChange(host, DEFAULT_PORT[kind][s], s);
          }}
        >
          <option value="tls">SSL/TLS</option>
          <option value="starttls">STARTTLS</option>
          <option value="none">None (not encrypted)</option>
        </select>
      </Field>
    </>
  );
}

// ---- app settings ----

type ProviderInfo = {
  id: AiProvider;
  label: string;
  hint: string;
  /** Models to offer before the live list loads. First is the default. */
  models: string[];
  cloud: boolean;
  /** Keychain entry for the API key, when the provider uses one. */
  keyName?: string;
  keyLabel?: string;
  keyHint?: string;
  /** Show the server address field. Hosted services use their own. */
  customUrl: boolean;
  defaultUrl: string;
  placeholderModel?: string;
};

// Keep in step with `AiProvider` in crates/core/src/ai.rs.
const PROVIDERS: ProviderInfo[] = [
  { id: "none", label: "Off", hint: "Mail still syncs. Nothing is sorted or summarized.", models: [], cloud: false, customUrl: false, defaultUrl: "" },
  {
    id: "anthropic",
    label: "Claude",
    hint: "Cloud. Mail text is sent to Anthropic for sorting.",
    models: ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"],
    cloud: true,
    keyName: "llm:anthropic",
    keyLabel: "Anthropic API key",
    keyHint: "Create one in the Claude Console under API keys. A Claude Pro or Max plan does not include API use.",
    customUrl: false,
    defaultUrl: "https://api.anthropic.com/v1",
  },
  {
    id: "openAi",
    label: "OpenAI",
    hint: "Cloud. Mail text is sent to OpenAI for sorting.",
    models: [],
    cloud: true,
    keyName: "llm:openai",
    keyLabel: "OpenAI API key",
    keyHint: "Create one on the OpenAI platform site. A ChatGPT plan does not include API use.",
    customUrl: false,
    defaultUrl: "https://api.openai.com/v1",
  },
  {
    id: "xai",
    label: "Grok",
    hint: "Cloud. Mail text is sent to xAI for sorting.",
    models: [],
    cloud: true,
    keyName: "llm:xai",
    keyLabel: "xAI API key",
    keyHint: "Create one in the xAI console.",
    customUrl: false,
    defaultUrl: "https://api.x.ai/v1",
  },
  {
    id: "zai",
    label: "Z.ai",
    hint: "Cloud. Mail text is sent to Z.ai for sorting.",
    models: ["glm-5.3", "glm-5.2", "glm-4.7"],
    cloud: true,
    keyName: "llm:zai",
    keyLabel: "Z.ai API key",
    keyHint: "Create one on the Z.ai platform. A GLM Coding Plan key only works in coding tools, so use a normal API key.",
    customUrl: false,
    defaultUrl: "https://api.z.ai/api/paas/v4",
  },
  {
    id: "openAiCompatible",
    label: "Your own AI machine",
    hint: "Any server with an OpenAI compatible API, such as LM Studio, vLLM or llama.cpp.",
    models: [],
    cloud: false,
    keyName: "llm:custom",
    keyLabel: "API key (if your server needs one)",
    customUrl: true,
    defaultUrl: "http://localhost:8000/v1",
    placeholderModel: "qwen2.5-7b-instruct",
  },
  {
    id: "ollama",
    label: "Ollama",
    hint: "Ollama on this laptop or on another machine.",
    models: [],
    cloud: false,
    customUrl: true,
    defaultUrl: "http://localhost:11434",
    placeholderModel: "qwen2.5:7b",
  },
];

const providerInfo = (id: AiProvider) => PROVIDERS.find((p) => p.id === id) ?? PROVIDERS[0];

function AppSettings() {
  const qc = useQueryClient();
  const settings = useQuery({ queryKey: ["settings"], queryFn: () => unwrap(api.getSettings()) });
  const [draft, setDraft] = useState<Settings | null>(null);

  // Load the saved values once. After that the form owns the draft, so a
  // refetch after saving never overwrites what the user is typing.
  useEffect(() => {
    if (settings.data && draft === null) setDraft(settings.data);
  }, [settings.data, draft]);

  const save = useMutation({
    mutationFn: (s: Settings) => unwrap(api.saveSettings(s)),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["settings"] }),
  });
  const testAi = useMutation({ mutationFn: () => unwrap(api.testAi()) });

  if (settings.isError) return <Notice kind="error">{String(settings.error)}</Notice>;
  if (!draft) return null;

  const set = (patch: Partial<Settings>) => setDraft({ ...draft, ...patch });
  const setGst = (patch: Partial<Settings["gst"]>) => setDraft({ ...draft, gst: { ...draft.gst, ...patch } });
  const setAi = (patch: Partial<Settings["ai"]>) => setDraft({ ...draft, ai: { ...draft.ai, ...patch } });
  const setMail = (patch: Partial<Settings["mail"]>) => setDraft({ ...draft, mail: { ...draft.mail, ...patch } });
  const provider = providerInfo(draft.ai.provider);
  const dirty = JSON.stringify(draft) !== JSON.stringify(settings.data);

  return (
    <form
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate(draft);
      }}
    >
      <fieldset disabled={save.isPending} className="contents">
        <Section title="AI" hint="Sorts new mail, writes the one line summaries and the morning briefing. It never sends anything.">
          <Field label="Provider" hint={provider.hint}>
            <div className="flex flex-wrap gap-1.5">
              {PROVIDERS.map((p) => (
                <button
                  key={p.id}
                  type="button"
                  disabled={draft.localOnly && p.cloud}
                  onClick={() => {
                    // Model names never carry over between providers.
                    if (p.id !== draft.ai.provider) setAi({ provider: p.id, model: p.models[0] ?? "", baseUrl: "" });
                  }}
                  className={`h-8 rounded-md border px-3 text-[13px] disabled:opacity-40 ${
                    draft.ai.provider === p.id ? "border-accent bg-accent-soft font-medium text-ink" : "border-line text-ink-2 hover:bg-hover"
                  }`}
                >
                  {p.label}
                </button>
              ))}
            </div>
          </Field>
          {provider.keyName && <SecretRow name={provider.keyName} label={provider.keyLabel!} hint={provider.keyHint} />}
          {draft.ai.provider !== "none" && (
            <div className={provider.customUrl ? "grid grid-cols-2 gap-4" : ""}>
              {provider.customUrl && (
                <Field label="Server address" hint="Leave empty for the default.">
                  <input
                    className={inputClass}
                    value={draft.ai.baseUrl}
                    placeholder={provider.defaultUrl}
                    onChange={(e) => setAi({ baseUrl: e.target.value })}
                  />
                </Field>
              )}
              <ModelPicker key={draft.ai.provider} ai={draft.ai} localOnly={draft.localOnly} info={provider} onChange={(model) => setAi({ model })} />
            </div>
          )}
          {draft.ai.provider !== "none" && (
            <div className="flex items-center gap-2">
              <Button variant="secondary" onClick={() => testAi.mutate()} disabled={testAi.isPending || dirty}>
                {testAi.isPending ? "Asking the model…" : "Test AI"}
              </Button>
              {dirty && <span className="text-xs text-muted">Save first, then test.</span>}
              {testAi.isSuccess && <Notice kind="ok">{testAi.data}</Notice>}
              {testAi.isError && <Notice kind="error">{testAi.error.message}</Notice>}
            </div>
          )}
          <div className="border-t border-line-soft pt-4">
            <Toggle
              checked={draft.localOnly}
              onChange={(localOnly) =>
                set({ localOnly, ai: localOnly && provider.cloud ? { ...draft.ai, provider: "none", model: "", baseUrl: "" } : draft.ai })
              }
              label="Local only mode"
              hint="Turns off every cloud AI provider. Only models on this laptop or on your own AI machine are used."
            />
          </div>
          <Field label="Morning briefing time" hint="The digest is rebuilt at this hour every day while the app is open.">
            <select className={`${inputClass} w-32`} value={draft.digestHour} onChange={(e) => set({ digestHour: Number(e.target.value) })}>
              {Array.from({ length: 24 }, (_, h) => (
                <option key={h} value={h}>
                  {String(h).padStart(2, "0")}:00
                </option>
              ))}
            </select>
          </Field>
        </Section>

        <Section title="Mail" hint="How messages are shown in the reader.">
          <Toggle
            checked={draft.mail.remoteImages}
            onChange={(remoteImages) => setMail({ remoteImages })}
            label="Load pictures from the internet"
            hint="Off by default. Remote pictures tell the sender when and where you opened the mail. When off, you can still show them for one message."
          />
          <Toggle
            checked={draft.mail.openLinks}
            onChange={(openLinks) => setMail({ openLinks })}
            label="Open links in your browser"
            hint="Click a link in a mail to open it. Point at a link first to see where it really goes."
          />
          <p className="text-xs text-muted">Scripts in mail never run. No mail client runs them, and here they could reach the app itself.</p>
        </Section>

        <Section
          title="Ignore rules"
          hint="Mail matching a rule is marked done and never sent to the AI. Patterns ignore case. The sender is matched as Name <address>."
        >
          <IgnoreRulesEditor rules={draft.mail.ignoreRules} onChange={(ignoreRules) => setMail({ ignoreRules })} />
        </Section>

        <Section title="Business">
          <div className="grid grid-cols-[1fr_110px] gap-4">
            <Field label="Business name" hint="Printed on quotes and invoices.">
              <input className={inputClass} value={draft.businessName} onChange={(e) => set({ businessName: e.target.value })} />
            </Field>
            <Field label="Currency">
              <input
                className={`${inputClass} uppercase`}
                maxLength={3}
                value={draft.currency}
                onChange={(e) => set({ currency: e.target.value.toUpperCase() })}
              />
            </Field>
          </div>
        </Section>

        <Section title="GST" hint="Each quote and invoice keeps the setting it was made with, so changing this never alters old documents.">
          <Toggle checked={draft.gst.enabled} onChange={(enabled) => setGst({ enabled })} label="Charge GST on quotes and invoices" />
          <div className="grid grid-cols-[110px_1fr] gap-4">
            <Field label="Rate (%)">
              <input
                className={inputClass}
                type="number"
                step="0.01"
                min="0"
                max="100"
                disabled={!draft.gst.enabled}
                value={draft.gst.rateBp / 100}
                onChange={(e) => setGst({ rateBp: Math.round(Number(e.target.value) * 100) })}
              />
            </Field>
            <Field label="GST registration number">
              <input
                className={inputClass}
                disabled={!draft.gst.enabled}
                value={draft.gst.registrationNo}
                onChange={(e) => setGst({ registrationNo: e.target.value })}
              />
            </Field>
          </div>
        </Section>

        <div
          className={`mb-6 flex max-w-2xl items-center gap-3 rounded-xl px-4 py-3 ${
            dirty ? "sticky bottom-4 border border-line bg-panel shadow-pop" : ""
          }`}
        >
          <Button type="submit" disabled={save.isPending || !dirty}>
            {save.isPending ? "Saving…" : "Save settings"}
          </Button>
          {dirty && !save.isPending && <span className="text-xs text-muted">Unsaved changes</span>}
          {save.isSuccess && !dirty && <Notice kind="ok">Saved.</Notice>}
          {save.isError && <Notice kind="error">{save.error.message}</Notice>}
        </div>
      </fieldset>
    </form>
  );
}

const OTHER = "__other__";

/** Picks a model from the provider's own list, or takes a typed name. */
function ModelPicker({
  ai,
  localOnly,
  info,
  onChange,
}: {
  ai: Settings["ai"];
  localOnly: boolean;
  info: ProviderInfo;
  onChange: (model: string) => void;
}) {
  // Refetch when the saved key changes, so a new key shows its models.
  const hasKey = useQuery({
    queryKey: ["secret", info.keyName],
    queryFn: () => unwrap(api.secretExists(info.keyName!)),
    enabled: !!info.keyName,
  });
  const needsKey = info.cloud && !hasKey.data;
  const list = useQuery({
    queryKey: ["models", ai.provider, ai.baseUrl, hasKey.data ?? null],
    queryFn: () => unwrap(api.listModels({ ...ai, model: "" }, localOnly)),
    enabled: !info.keyName || hasKey.isSuccess,
    staleTime: 5 * 60_000,
    retry: false,
  });
  const models = list.data?.models ?? info.models;
  const [typing, setTyping] = useState(false);
  const known = models.includes(ai.model);
  const showInput = typing || models.length === 0 || (ai.model !== "" && !known);

  // A fresh setup with no model yet takes the first one offered.
  useEffect(() => {
    if (!ai.model && models.length > 0 && !typing) onChange(models[0]);
  }, [ai.model, models, typing, onChange]);

  let hint: ReactNode = null;
  if (list.isFetching) hint = "Loading the model list…";
  else if (needsKey && info.models.length === 0) hint = "Save the API key to see the models your account can use.";
  else if (list.data?.error) hint = `Could not load the full model list. ${list.data.error}`;
  else if (list.isError) hint = list.error.message;

  return (
    <Field label="Model" hint={hint}>
      <div className="flex gap-2">
        {models.length > 0 && (
          <select
            className={`${inputClass} flex-1`}
            value={showInput ? OTHER : ai.model}
            onChange={(e) => {
              if (e.target.value === OTHER) {
                setTyping(true);
              } else {
                setTyping(false);
                onChange(e.target.value);
              }
            }}
          >
            {models.map((m) => (
              <option key={m} value={m}>
                {m}
              </option>
            ))}
            <option value={OTHER}>Other model…</option>
          </select>
        )}
        {showInput && (
          <input
            className={`${inputClass} flex-1`}
            value={ai.model}
            placeholder={info.placeholderModel ?? "Model name"}
            onChange={(e) => onChange(e.target.value)}
          />
        )}
        <Button variant="secondary" size="md" title="Reload the model list" onClick={() => list.refetch()} disabled={list.isFetching}>
          <RefreshCw size={13} className={list.isFetching ? "animate-spin" : ""} />
        </Button>
      </div>
    </Field>
  );
}

function SecretRow({ name, label, hint }: { name: string; label: string; hint?: string }) {
  const qc = useQueryClient();
  const exists = useQuery({ queryKey: ["secret", name], queryFn: () => unwrap(api.secretExists(name)) });
  const [value, setValue] = useState("");
  const refresh = () => qc.invalidateQueries({ queryKey: ["secret", name] });

  // Recheck the keychain after every attempt. A failed audit write still
  // means the key changed, so success alone is not a reliable signal.
  const save = useMutation({
    mutationFn: () => unwrap(api.setSecret(name, value)),
    onSuccess: () => setValue(""),
    onSettled: refresh,
  });
  const remove = useMutation({ mutationFn: () => unwrap(api.deleteSecret(name)), onSettled: refresh });

  return (
    <Field
      label={label}
      hint={exists.isError ? `Keychain unavailable: ${exists.error.message}` : `${hint ? `${hint} ` : ""}Stored in this computer's keychain. Never shown again.`}
    >
      <div className="flex gap-2">
        <input
          className={`${inputClass} flex-1`}
          type="password"
          autoComplete="off"
          disabled={save.isPending}
          placeholder={exists.data ? "Saved. Type a new key to replace it." : "Not set"}
          value={value}
          onChange={(e) => setValue(e.target.value)}
        />
        <Button variant="secondary" disabled={!value || save.isPending} onClick={() => save.mutate()}>
          Save key
        </Button>
        {exists.data && (
          <Button variant="danger" disabled={remove.isPending} onClick={() => remove.mutate()}>
            Remove
          </Button>
        )}
      </div>
      {save.isError && <Notice kind="error">{save.error.message}</Notice>}
      {remove.isError && <Notice kind="error">{remove.error.message}</Notice>}
    </Field>
  );
}

// ---- ignore rules ----

function IgnoreRulesEditor({ rules, onChange }: { rules: IgnoreRule[]; onChange: (r: IgnoreRule[]) => void }) {
  const update = (i: number, patch: Partial<IgnoreRule>) => onChange(rules.map((r, j) => (j === i ? { ...r, ...patch } : r)));
  return (
    <div className="flex flex-col gap-3">
      {rules.length === 0 && <p className="text-xs text-muted">No rules. All mail goes to the AI.</p>}
      {rules.map((r, i) => (
        <div key={i} className="rounded-lg border border-line-soft p-3">
          <div className="mb-2 flex items-center gap-2">
            <input
              className={`${inputClass} flex-1 font-medium`}
              value={r.name}
              placeholder="Rule name"
              onChange={(e) => update(i, { name: e.target.value })}
              aria-label="Rule name"
            />
            <label className="flex items-center gap-1.5 text-xs text-ink-2">
              <input type="checkbox" checked={r.enabled} onChange={(e) => update(i, { enabled: e.target.checked })} />
              On
            </label>
            <Button variant="ghost" size="sm" onClick={() => onChange(rules.filter((_, j) => j !== i))} title="Delete this rule">
              <Trash2 size={13} />
            </Button>
          </div>
          <div className="grid grid-cols-2 gap-3">
            <Field label="Sender pattern" hint="Empty matches any sender.">
              <input className={`${inputClass} font-mono text-xs`} value={r.from} onChange={(e) => update(i, { from: e.target.value })} placeholder="@example\.com>$" />
            </Field>
            <Field label="Subject pattern" hint="Empty matches any subject.">
              <input className={`${inputClass} font-mono text-xs`} value={r.subject} onChange={(e) => update(i, { subject: e.target.value })} placeholder="receipt|statement" />
            </Field>
          </div>
        </div>
      ))}
      <div>
        <Button variant="secondary" size="sm" onClick={() => onChange([...rules, { name: "", enabled: true, from: "", subject: "" }])}>
          <Plus size={13} /> Add rule
        </Button>
      </div>
    </div>
  );
}
