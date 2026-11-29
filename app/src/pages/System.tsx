import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, unwrap } from "../api";
import { Button, Notice, PageHeader, Section } from "../components/ui";

const when = (ms: number) => new Date(ms).toLocaleString();

export function SystemPage() {
  const qc = useQueryClient();
  const info = useQuery({ queryKey: ["info"], queryFn: () => api.appInfo() });
  const jobs = useQuery({ queryKey: ["jobs"], queryFn: () => unwrap(api.recentJobs(20)), refetchInterval: 2000 });
  const audit = useQuery({ queryKey: ["audit"], queryFn: () => unwrap(api.recentAudit(20)), refetchInterval: 5000 });
  const ping = useMutation({
    mutationFn: () => unwrap(api.enqueuePing()),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["jobs"] }),
  });

  return (
    <div>
      <PageHeader title="System">Where data lives, background jobs and the audit log.</PageHeader>

      <Section title="App">
        <dl className="grid grid-cols-[8rem_1fr] gap-y-1 text-sm">
          <dt className="text-zinc-500">Version</dt>
          <dd>{info.data?.version}</dd>
          <dt className="text-zinc-500">Data folder</dt>
          <dd className="break-all font-mono text-xs">{info.data?.dataDir}</dd>
          <dt className="text-zinc-500">Database</dt>
          <dd className="break-all font-mono text-xs">{info.data?.database}</dd>
        </dl>
      </Section>

      <Section title="Background jobs">
        <div>
          <Button variant="secondary" onClick={() => ping.mutate()} disabled={ping.isPending}>
            Run a test job
          </Button>
        </div>
        {ping.isError && <Notice kind="error">Could not queue the test job: {ping.error.message}</Notice>}
        {jobs.isError && <Notice kind="error">Could not load jobs: {jobs.error.message}</Notice>}
        <Table
          head={["Kind", "Status", "Attempts", "Created", "Last error"]}
          rows={(jobs.data ?? []).map((j) => [j.kind, j.status, `${j.attempts}/${j.maxAttempts}`, when(j.createdAt), j.lastError ?? ""])}
          empty={jobs.isError ? "" : "No jobs yet."}
        />
      </Section>

      <Section title="Audit log">
        {audit.isError && <Notice kind="error">Could not load the audit log: {audit.error.message}</Notice>}
        <Table
          head={["When", "Who", "Action", "Subject"]}
          rows={(audit.data ?? []).map((a) => [when(a.at), a.actor, a.action, a.subject ?? ""])}
          empty={audit.isError ? "" : "Nothing recorded yet."}
        />
      </Section>
    </div>
  );
}

function Table({ head, rows, empty }: { head: string[]; rows: string[][]; empty: string }) {
  if (rows.length === 0) return empty ? <p className="text-sm text-zinc-500">{empty}</p> : null;
  return (
    <table className="w-full text-left text-sm">
      <thead className="text-xs text-zinc-500">
        <tr>{head.map((h) => <th key={h} className="pb-2 font-medium">{h}</th>)}</tr>
      </thead>
      <tbody>
        {rows.map((r, i) => (
          <tr key={i} className="border-t border-zinc-100 dark:border-zinc-800">
            {r.map((c, j) => <td key={j} className="py-1.5 pr-3">{c}</td>)}
          </tr>
        ))}
      </tbody>
    </table>
  );
}
