import type { ReactNode } from "react";

export function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="mb-8 animate-rise-in">
      <h2 className="mb-3 font-mono text-[11px] uppercase tracking-[0.25em] text-ink-dim">{title}</h2>
      {children}
    </section>
  );
}
