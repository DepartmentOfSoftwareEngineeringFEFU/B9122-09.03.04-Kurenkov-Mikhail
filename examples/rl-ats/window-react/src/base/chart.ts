/** Тёмная тема lightweight-charts в тон host'а + авто-resize по контейнеру. */
import { createChart, type IChartApi } from "lightweight-charts";

export function createDarkChart(
  host: HTMLElement,
  height = 240,
): {
  chart: IChartApi;
  dispose: () => void;
} {
  const chart = createChart(host, {
    layout: {
      background: { color: "transparent" },
      fontSize: 11,
    },
    timeScale: {
      timeVisible: true,
      secondsVisible: true,
    },
    width: host.clientWidth || 480,
    height,
  });
  const ro = new ResizeObserver(() =>
    chart.applyOptions({ width: host.clientWidth }),
  );
  ro.observe(host);
  return {
    chart,
    dispose: () => {
      ro.disconnect();
      chart.remove();
    },
  };
}
