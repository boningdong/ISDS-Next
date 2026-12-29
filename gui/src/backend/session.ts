import { invoke, isTauri } from "@tauri-apps/api/core";
import { z } from "zod";

export function message(error: unknown) {
  const result = z.object({ message: z.string() }).safeParse(error);
  return result.success ? result.data.message : String(error);
}
export async function connect(simulator = false) {
  if (!isTauri()) throw new Error("Open the desktop application to connect.");
  z.null().parse(await invoke("connect", { simulator }));
}
