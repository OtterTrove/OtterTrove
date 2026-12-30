import { reactive, ref, type ComputedRef, type InjectionKey } from "vue";
import type { Metadata } from "./api";

export type ActiveJobs = Record<string, Metadata>;
export const progressKey: InjectionKey<ComputedRef<ActiveJobs>> =
  Symbol("job progress");

// Only surface actual outstanding requests. Fast polls should never flash the bar.
export const slowRequests = ref(0);
export async function trackWait<T>(run: () => Promise<T>) {
  let visible = false;
  const timer = setTimeout(() => {
    visible = true;
    slowRequests.value++;
  }, 400);
  try {
    return await run();
  } finally {
    clearTimeout(timer);
    if (visible) slowRequests.value--;
  }
}

export function measuredRange(job?: Metadata) {
  if (!job) return;
  if (
    typeof job.bytes === "number" &&
    Number(job.size) > 0 &&
    job.phase !== "link"
  )
    return { value: job.bytes, max: Number(job.size) };
  if (Number(job.sources_total) > 1 && Number(job.total) === 1)
    return { value: Number(job.sources_done), max: Number(job.sources_total) };
  if (Number(job.total) > 0)
    return { value: Number(job.completed), max: Number(job.total) };
}

interface Transfer {
  title: string;
  received?: number;
  size?: number;
  rate?: number;
}
export const transfers = reactive(new Map<string, Transfer>());
export function startTransfer(key: string, title: string) {
  const detail = reactive<Transfer>({ title });
  transfers.set(key, detail);
  let last = 0,
    baseline = 0;
  let expiry: ReturnType<typeof setTimeout> | undefined;
  function report([received, size]: [number, number | null]) {
    detail.received = received;
    detail.size = size || undefined;
    const now = performance.now();
    if (!last || now - last >= 750) {
      if (last)
        detail.rate = Math.round(((received - baseline) * 1000) / (now - last));
      clearTimeout(expiry);
      expiry = setTimeout(() => {
        detail.rate = undefined;
      }, 3000);
      last = now;
      baseline = received;
    }
  }
  return {
    finish() {
      clearTimeout(expiry);
      if (transfers.get(key) === detail) transfers.delete(key);
    },
    async channel() {
      const { Channel } = await import("@tauri-apps/api/core");
      const channel = new Channel<[number, number | null]>();
      channel.onmessage = report;
      return channel;
    },
    stream(response: Response) {
      if (!response.body) throw new Error("服务端未返回文件内容。");
      const size = response.headers.has("Content-Encoding")
        ? null
        : Number(response.headers.get("Content-Length")) || null;
      let received = 0;
      return response.body.pipeThrough(
        new TransformStream<Uint8Array, Uint8Array>({
          transform(chunk, controller) {
            received += chunk.byteLength;
            report([received, size]);
            controller.enqueue(chunk);
          },
        }),
      );
    },
  };
}
