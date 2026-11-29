import { PageHeader } from "../components/ui";

export function Placeholder({ title, phase, text }: { title: string; phase: number; text: string }) {
  return (
    <div>
      <PageHeader title={title}>{text}</PageHeader>
      <div className="max-w-2xl rounded-lg border border-dashed border-zinc-300 p-8 text-center text-sm text-zinc-500 dark:border-zinc-700">
        Coming in phase {phase}.
      </div>
    </div>
  );
}
