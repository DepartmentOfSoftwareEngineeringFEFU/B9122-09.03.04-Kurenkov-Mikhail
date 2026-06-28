export function ErrorLine({ message }: { message: string }) {
  if (!message) return null;
  return <div className="mb-3 font-mono text-xs text-state-failed">{message}</div>;
}
