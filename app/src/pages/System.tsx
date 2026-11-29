import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, unwrap } from "../api";
import { Button, Notice, Section, TopBar } from "../components/ui";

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
    <>
    <TopBar title="System" sub="Where data lives, background jobs and the audit log" />
    <div className="flex-1 overflow-y-auto px-8 py-6">

      <Section title="App">
        <dl className="grid grid-cols-[8rem_1fr] gap-y-1">
          <dt className="text-muted">Version</dt>
          <dd>{info.data?.version}</dd>
          <dt className="text-muted">Data folder</dt>
          <dd className="selectable break-all font-mono text-xs">{info.data?.dataDir}</dd>
          <dt className="text-muted">Database</dt>
          <dd className="selectable break-all font-mono text-xs">{info.data?.database}</dd>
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
    </>
  );
}

function Table({ head, rows, empty }: { head: string[]; rows: string[][]; empty: string }) {
  if (rows.length === 0) return empty ? <p className="text-muted">{empty}</p> : null;
  return (
    <table className="w-full text-left">
      <thead className="text-xs text-muted">
        <tr>{head.map((h) => <th key={h} className="pb-2 font-medium">{h}</th>)}</tr>
      </thead>
      <tbody>
        {rows.map((r, i) => (
          <tr key={i} className="border-t border-line-soft">
            {r.map((c, j) => <td key={j} className="py-1.5 pr-3">{c}</td>)}
          </tr>
        ))}
      </tbody>
    </table>
  );
}
