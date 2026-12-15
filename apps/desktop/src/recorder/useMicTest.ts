import { useEffect, useRef, useState } from "react";
import { MIC_TEST_MS, type MicTestApi, type MicTestResult } from "./micTest";

export type MicTestStatus =
  | { kind: "idle" }
  | { kind: "recording"; startedAt: number; cancelling: boolean; cancelError?: string }
  | { kind: "ready"; sample: MicTestResult }
  | { kind: "failed"; error: string };

type Request = { discarded: boolean; cancelling: boolean };

const describeError = (error: unknown) => error instanceof Error ? error.message : String(error);

export function useMicTest(api: MicTestApi) {
  const [status, setStatus] = useState<MicTestStatus>({ kind: "idle" });
  const pending = useRef<Request | null>(null);

  useEffect(() => () => {
    if (!pending.current) return;
    pending.current = null;
    void api.cancel().catch(() => undefined);
  }, [api]);

  const start = async (deviceId: string) => {
    if (pending.current) return;
    const request = { discarded: false, cancelling: false };
    pending.current = request;
    setStatus({ kind: "recording", startedAt: Date.now(), cancelling: false });
    try {
      const sample = await api.start(deviceId, MIC_TEST_MS);
      if (pending.current === request) setStatus(sample && !request.discarded ? { kind: "ready", sample } : { kind: "idle" });
    } catch (error) {
      if (pending.current === request) setStatus(request.discarded ? { kind: "idle" } : { kind: "failed", error: describeError(error) });
    } finally {
      if (pending.current === request) pending.current = null;
    }
  };

  const cancel = async () => {
    const request = pending.current;
    if (!request) {
      setStatus({ kind: "idle" });
      return;
    }
    request.discarded = true;
    if (request.cancelling) return;
    request.cancelling = true;
    setStatus((s) => s.kind === "recording" ? { ...s, cancelling: true, cancelError: undefined } : s);
    let cancelError: string | undefined;
    try {
      if (await api.cancel()) return;
      cancelError = "Microphone test is finishing.";
    } catch (error) {
      cancelError = describeError(error);
    }
    if (pending.current !== request) return;
    request.cancelling = false;
    setStatus((s) => s.kind === "recording" ? { ...s, cancelling: false, cancelError } : s);
  };

  return { status, start, cancel, busy: status.kind === "recording" };
}
