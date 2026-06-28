/**
 * Shared base window: log view + pluggable chart/table/graph slot.
 * Each task entry passes its own `renderContent` to customise the upper panel.
 */
import { useEffect, useState } from "react";
import type { QflowSdk, WindowContext } from "@qflow/sdk";

interface Props {
  sdk: QflowSdk;
  ctx: WindowContext;
  title: string;
  renderContent: (sdk: QflowSdk, ctx: WindowContext) => React.ReactNode;
}

export function RunWindow({ sdk, ctx, title, renderContent }: Props) {
  const [status, setStatus] = useState<string>("…");

  useEffect(() => {
    let cancelled = false;

    void (async () => {
      try {
        const run = await sdk.getRun(ctx.runId);
        if (!cancelled) setStatus(run.status ?? "unknown");
      } catch {}
    })();

    const unsub = sdk.events.subscribe(`run/${ctx.runId}`, (ev: unknown) => {
      const e = ev as {
        kind?: string;
        run?: { status?: string };
        lines?: string[];
      };
      if (e.kind === "RunChanged" && e.run?.status) setStatus(e.run.status);
    });

    return () => {
      cancelled = true;
      unsub();
    };
  }, [sdk, ctx.runId]);

  return (
    <div className="bg-bg border border-line rounded p-2 flex flex-col gap-2">
      <div className="flex gap-2 items-baseline">
        <span className="font-mono text-[11px] uppercase tracking-wider text-ink-faint">
          {title}
        </span>
        <span className="font-mono text-xs text-signal">{status}</span>
        <span className="font-mono text-[11px] text-ink-faint">
          run #{ctx.runId}
        </span>
      </div>
      <div>{renderContent(sdk, ctx)}</div>
    </div>
  );
}
