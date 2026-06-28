// @vitest-environment node
import { describe, it, expect, vi } from "vitest";
import { LogPoller, isTerminal, isImageTerminal } from "./poll";

describe("isTerminal", () => {
  it("recognises terminal statuses", () => {
    expect(isTerminal("succeeded")).toBe(true);
    expect(isTerminal("FAILED")).toBe(true);
    expect(isTerminal("cancelled")).toBe(true);
  });
  it("treats live statuses as non-terminal", () => {
    expect(isTerminal("running")).toBe(false);
    expect(isTerminal("queued")).toBe(false);
  });
});

describe("isImageTerminal", () => {
  it("recognises terminal image statuses", () => {
    expect(isImageTerminal("ready")).toBe(true);
    expect(isImageTerminal("FAILED")).toBe(true);
  });
  it("treats live statuses as non-terminal", () => {
    expect(isImageTerminal("building")).toBe(false);
    expect(isImageTerminal("pending")).toBe(false);
  });
});

/** Управляемый планировщик: собирает запланированные коллбэки, запускаем вручную. */
function manualScheduler() {
  const queue: Array<() => void> = [];
  const schedule = (cb: () => void) => {
    queue.push(cb);
    return queue.length as unknown as ReturnType<typeof setTimeout>;
  };
  const flush = async () => {
    const cbs = queue.splice(0);
    for (const cb of cbs) {
      cb();
      await Promise.resolve();
      await Promise.resolve();
    }
  };
  return { schedule, flush, pending: () => queue.length };
}

describe("LogPoller", () => {
  it("keeps polling while running and stops on terminal status", async () => {
    const statuses = ["running", "running", "succeeded"];
    let i = 0;
    const tick = vi.fn(async () => ({ status: statuses[Math.min(i++, 2)] }));
    const s = manualScheduler();
    const poller = new LogPoller(tick, isTerminal, 10, s.schedule);

    poller.start();
    await Promise.resolve();
    await Promise.resolve();
    expect(tick).toHaveBeenCalledTimes(1); // первый опрос — running
    expect(s.pending()).toBe(1); // запланирован следующий

    await s.flush(); // второй running → планирует ещё
    expect(tick).toHaveBeenCalledTimes(2);
    expect(s.pending()).toBe(1);

    await s.flush(); // succeeded → стоп
    expect(tick).toHaveBeenCalledTimes(3);
    expect(poller.running).toBe(false);
    expect(s.pending()).toBe(0);
  });

  it("stop() cancels further polling", async () => {
    const tick = vi.fn(async () => ({ status: "running" }));
    const s = manualScheduler();
    const poller = new LogPoller(tick, isTerminal, 10, s.schedule);
    poller.start();
    await Promise.resolve();
    await Promise.resolve();
    poller.stop();
    expect(poller.running).toBe(false);
    await s.flush();
    expect(tick).toHaveBeenCalledTimes(1);
  });

  it("uses the injected terminal predicate (image build)", async () => {
    const statuses = ["building", "ready"];
    let i = 0;
    const tick = vi.fn(async () => ({ status: statuses[Math.min(i++, 1)] }));
    const s = manualScheduler();
    const poller = new LogPoller(tick, isImageTerminal, 10, s.schedule);

    poller.start();
    await Promise.resolve();
    await Promise.resolve();
    expect(tick).toHaveBeenCalledTimes(1); // building — продолжаем
    expect(s.pending()).toBe(1);

    await s.flush(); // ready → стоп
    expect(tick).toHaveBeenCalledTimes(2);
    expect(poller.running).toBe(false);
  });
});
