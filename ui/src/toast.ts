import { computed, ref } from "vue";

export type Tone = "success" | "info" | "warning" | "error";
interface Notification {
  id: number;
  text: string;
  tone: Tone;
  revision: number;
}
const queue = ref<Notification[]>([]);
const visible = computed(() => queue.value.slice(0, 3));
let nextId = 0,
  enabled = false;

function push(tone: Tone, text: string) {
  if (!enabled || !text.trim()) return;
  const existing = queue.value.find(
    (item) => item.text === text && item.tone === tone,
  );
  if (existing) {
    existing.revision++;
    return;
  }
  queue.value.push({ id: ++nextId, text, tone, revision: 0 });
}
function dismiss(id: number) {
  queue.value = queue.value.filter((item) => item.id !== id);
}
export function setToastSession(active: boolean) {
  enabled = active;
  if (!active) queue.value = [];
}
const notifications = {
  success: (text: string) => push("success", text),
  info: (text: string) => push("info", text),
  warning: (text: string) => push("warning", text),
  error: (text: string) => push("error", text),
  failed: (action: string, cause: unknown) =>
    push(
      "error",
      action +
        "失败：" +
        (cause instanceof Error ? cause.message : String(cause)),
    ),
  visible,
  dismiss,
};
export function useToast() {
  return notifications;
}
