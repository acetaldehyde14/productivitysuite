import type { ReactNode } from "react";
import { Clock } from "lucide-react";
import { Empty, TopBar } from "../components/ui";

export function Placeholder({ title, phase, children }: { title: string; phase: number; children: ReactNode }) {
  return (
    <>
      <TopBar title={title} />
      <div className="flex flex-1 items-center justify-center">
        <Empty icon={<Clock size={22} />} title={`Coming in phase ${phase}`}>
          {children}
        </Empty>
      </div>
    </>
  );
}
