import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CheckCircle2, XCircle } from "lucide-react";
import { api, unwrap, type AiProvider, type ConnectionTest, type MailAccount, type Security, type Settings } from "../api";
import { Button, Field, inputClass, Notice, Section, Toggle, TopBar } from "../components/ui";
import { ago } from "../lib/format";

export function SettingsPage() {
  return (
    <>
      <TopBar title="Settings" />
      <div className="flex-1 overflow-y-auto px-8 py-6">
        <MailAccountSection />
        <AppSettings />
      </div>
    </>
  );
}

// ---- mail account ----

const EMPTY: MailAccount = {
  id: "",
  address: "",
  displayName: "",
  username: "",
  imapHost: "",
  imapPort: 993,
  imapSecurity: "tls",
  smtpHost: "",
  smtpPort: 465,
  smtpSecurity: "tls",
};

const DEFAULT_PORT: Record<"imap" | "smtp", Record<Security, number>> = {
  imap: { tls: 993, starttls: 143 },
  smtp: { tls: 465, starttls: 587 },
};

function MailAccountSection() {
  const qc = useQueryClient();
  const accounts = useQuery({ queryKey: ["accounts"], queryFn: () => unwrap(api.listAccounts()) });
  const current = accounts.data?.[0];
  const [draft, setDraft] = useState<MailAccount | null>(null);
  const [password, setPassword] = useState("");
  const [test, setTest] = useState<ConnectionTest | null>(null);

  useEffect(() => {
    if (accounts.data && draft === null) setDraft(current?.account ?? EMPTY);
  }, [accounts.data, current, draft]);

  const refresh = () => qc.invalidateQueries({ queryKey: ["accounts"] });
  const save = useMutation({
    mutationFn: () => unwrap(api.saveAccount(draft!, password || null)),
    onSuccess: (a) => {
      setDraft(a);
      setPassword("");
    },
    onSettled: refresh,
  });
  const check = useMutation({
    mutationFn: () => unwrap(api.testAccount(draft!, password || null)),
    onMutate: () => setTest(null),
    onSuccess: setTest,
  });
  const remove = useMutation({
    mutationFn: () => unwrap(api.deleteAccount(current!.account.id)),
    onSuccess: () => {
      setDraft(EMPTY);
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
    const domain = address.split("@")[1];
    const guess = domain && domain.includes(".") ? `mail.${domain}` : "";
    set({
      address,
      imapHost: draft.imapHost && draft.imapHost !== guessFor(draft.address) ? draft.imapHost : guess,
      smtpHost: draft.smtpHost && draft.smtpHost !== guessFor(draft.address) ? draft.smtpHost : guess,
    });
  };

  const busy = save.isPending || check.isPending || remove.isPending;
  const needsPassword = !current?.hasPassword && !password;

  return (
    <Section
      title="Mail account"
      hint="Your company's own mail server. The password goes into this computer's keychain, never the app database."
    >
      {current && (
        <div className="-mt-1 text-xs text-muted">
          {current.lastError ? (
            <span className="text-danger">Last sync failed: {current.lastError}</span>
          ) : current.lastSyncAt ? (
            <>Last synced {ago(current.lastSyncAt)}. New mail arrives within seconds while the app is open.</>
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
        <Field label="Login name" hint="Leave empty if it is the email address.">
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

      <ServerRow
        label="Incoming (IMAP)"
        host={draft.imapHost}
        port={draft.imapPort}
        security={draft.imapSecurity}
        onChange={(host, port, security) => set({ imapHost: host, imapPort: port, imapSecurity: security })}
        kind="imap"
      />
      <ServerRow
        label="Outgoing (SMTP)"
        host={draft.smtpHost}
        port={draft.smtpPort}
        security={draft.smtpSecurity}
        onChange={(host, port, security) => set({ smtpHost: host, smtpPort: port, smtpSecurity: security })}
        kind="smtp"
      />

      {test && (
        <div className="flex flex-col gap-1 rounded-lg border border-line bg-sunken px-3 py-2 text-xs">
          <Result ok={!test.imapError} label={test.imapError ?? `IMAP works. ${test.inboxCount ?? 0} messages in the inbox.`} />
          <Result ok={!test.smtpError} label={test.smtpError ?? "SMTP login works. Nothing was sent."} />
        </div>
      )}

      <div className="flex items-center gap-2">
        <Button onClick={() => save.mutate()} disabled={busy || needsPassword}>
          {save.isPending ? "Saving…" : current ? "Save account" : "Add account"}
        </Button>
        <Button variant="secondary" onClick={() => check.mutate()} disabled={busy || needsPassword}>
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
  return d && d.includes(".") ? `mail.${d}` : "";
}

function Result({ ok, label }: { ok: boolean; label: string }) {
  return (
    <div className={`flex items-start gap-1.5 ${ok ? "text-ok" : "text-danger"}`}>
      {ok ? <CheckCircle2 size={13} className="mt-px shrink-0" /> : <XCircle size={13} className="mt-px shrink-0" />}
      <span>{label}</span>
    </div>
  );
}

function ServerRow({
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
  kind: "imap" | "smtp";
}) {
  return (
    <div className="grid grid-cols-[1fr_90px_150px] gap-3">
      <Field label={`${label} server`}>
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
        </select>
      </Field>
    </div>
  );
}

// ---- app settings ----

const PROVIDERS: { id: AiProvider; label: string; hint: string; model: string }[] = [
  { id: "none", label: "Off", hint: "Mail still syncs. Nothing is sorted or summarized.", model: "" },
  { id: "openAi", label: "OpenAI", hint: "Cloud. Mail text is sent to OpenAI for sorting.", model: "gpt-4o-mini" },
  {
    id: "openAiCompatible",
    label: "Your own AI machine",
    hint: "Any server with an OpenAI compatible API, such as LM Studio, vLLM or llama.cpp.",
    model: "qwen2.5-7b-instruct",
  },
  { id: "ollama", label: "Ollama", hint: "Ollama on this laptop or on another machine.", model: "qwen2.5:7b" },
];

const KEY_NAME: Partial<Record<AiProvider, string>> = { openAi: "llm:openai", openAiCompatible: "llm:custom" };
const DEFAULT_URL: Record<AiProvider, string> = {
  none: "",
  openAi: "https://api.openai.com/v1",
  openAiCompatible: "http://localhost:8000/v1",
  ollama: "http://localhost:11434",
};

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
  const provider = PROVIDERS.find((p) => p.id === draft.ai.provider)!;
  const keyName = KEY_NAME[draft.ai.provider];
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
                  disabled={draft.localOnly && p.id === "openAi"}
                  onClick={() => setAi({ provider: p.id, model: draft.ai.model || p.model, baseUrl: "" })}
                  className={`h-8 rounded-md border px-3 text-[13px] disabled:opacity-40 ${
                    draft.ai.provider === p.id ? "border-accent bg-accent-soft font-medium text-ink" : "border-line text-ink-2 hover:bg-hover"
                  }`}
                >
                  {p.label}
                </button>
              ))}
            </div>
          </Field>
          {draft.ai.provider !== "none" && (
            <div className="grid grid-cols-2 gap-4">
              <Field label="Server address" hint="Leave empty for the default.">
                <input
                  className={inputClass}
                  value={draft.ai.baseUrl}
                  placeholder={DEFAULT_URL[draft.ai.provider]}
                  onChange={(e) => setAi({ baseUrl: e.target.value })}
                />
              </Field>
              <Field label="Model">
                <input className={inputClass} value={draft.ai.model} placeholder={provider.model} onChange={(e) => setAi({ model: e.target.value })} />
              </Field>
            </div>
          )}
          {keyName && <SecretRow name={keyName} label={draft.ai.provider === "openAi" ? "OpenAI API key" : "API key (if your server needs one)"} />}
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
              onChange={(localOnly) => set({ localOnly, ai: localOnly && draft.ai.provider === "openAi" ? { ...draft.ai, provider: "none" } : draft.ai })}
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

function SecretRow({ name, label }: { name: string; label: string }) {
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
    <Field label={label} hint={exists.isError ? `Keychain unavailable: ${exists.error.message}` : "Stored in this computer's keychain. Never shown again."}>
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
