// Thin layer over the generated bindings. Fallible commands come back as
// { status, data | error }; `unwrap` turns that into a value or a thrown error,
// which is what TanStack Query expects.
import { commands, type CmdError } from "./bindings";

export * from "./bindings";

type Res<T> = { status: "ok"; data: T } | { status: "error"; error: CmdError };

export class ApiError extends Error {
  kind: string;
  constructor(e: CmdError) {
    super(e.message);
    this.kind = e.kind;
  }
}

export async function unwrap<T>(p: Promise<Res<T>>): Promise<T> {
  const r = await p;
  if (r.status === "error") throw new ApiError(r.error);
  return r.data;
}

export const api = commands;
