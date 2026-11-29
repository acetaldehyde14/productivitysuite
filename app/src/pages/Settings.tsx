import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, unwrap, type Settings } from "../api";
import { Button, Field, inputClass, Notice, PageHeader, Section, Toggle } from "../components/ui";

export function SettingsPage() {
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

  if (settings.isError) return <Notice kind="error">{String(settings.error)}</Notice>;
  if (!draft) return <p className="text-sm text-zinc-500">Loading settings…</p>;

  const set = (patch: Partial<Settings>) => setDraft({ ...draft, ...patch });
  const setGst = (patch: Partial<Settings["gst"]>) => setDraft({ ...draft, gst: { ...draft.gst, ...patch } });

  return (
    <div>
      <PageHeader title="Settings">Business details, GST and AI provider keys.</PageHeader>

      <form
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate(draft);
        }}
      >
        <fieldset disabled={save.isPending} className="contents">
        <Section title="Business">
          <Field label="Business name" hint="Printed on quotes and invoices.">
            <input className={inputClass} value={draft.businessName} onChange={(e) => set({ businessName: e.target.value })} />
          </Field>
          <Field label="Currency" hint="Three letter code. SGD by default.">
            <input
              className={`${inputClass} w-24 uppercase`}
              maxLength={3}
              value={draft.currency}
              onChange={(e) => set({ currency: e.target.value.toUpperCase() })}
            />
          </Field>
        </Section>

        <Section title="GST">
          <Toggle checked={draft.gst.enabled} onChange={(enabled) => setGst({ enabled })} label="Charge GST on quotes and invoices" />
          <p className="text-xs text-zinc-500">
            When on, documents show GST lines, totals with and without GST, and the tax invoice fields. Each document keeps the
            setting it was made with, so changing this never alters old ones.
          </p>
          <Field label="GST rate (%)">
            <input
              className={`${inputClass} w-24`}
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
        </Section>

        <Section title="AI privacy">
          <Toggle checked={draft.localOnly} onChange={(localOnly) => set({ localOnly })} label="Local only mode" />
          <p className="text-xs text-zinc-500">
            Turns off every cloud AI provider. Only models on this laptop or on your own AI machine are used.
          </p>
        </Section>

        <div className="mb-8 flex items-center gap-3">
          <Button type="submit" disabled={save.isPending}>
            {save.isPending ? "Saving…" : "Save settings"}
          </Button>
          {save.isSuccess && <Notice kind="ok">Saved.</Notice>}
          {save.isError && <Notice kind="error">{save.error.message}</Notice>}
        </div>
        </fieldset>
      </form>

      <Section title="AI provider keys">
        <p className="text-xs text-zinc-500">
          Keys go into your computer's keychain, not the app database. The app can use a saved key but never shows it again.
        </p>
        <SecretRow name="llm:openai" label="OpenAI API key" />
        <SecretRow name="llm:anthropic" label="Anthropic API key" />
        <SecretRow name="llm:custom" label="Your own AI machine (OpenAI compatible) key" />
      </Section>
    </div>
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
    <Field label={label} hint={exists.isError ? `Keychain unavailable: ${exists.error.message}` : undefined}>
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
          Save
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
