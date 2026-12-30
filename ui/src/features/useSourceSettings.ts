import { computed, ref, type Ref } from "vue";
import { useQuery, useQueryClient } from "@tanstack/vue-query";
import { request, ApiError, type Settings } from "../api";
import { useSessionEnabled } from "../session";
import { useToast } from "../toast";

export const groups = {
  normal: "普通标识",
  cid: "CID",
  fc2: "FC2",
  getchu: "Getchu",
  gyutto: "Gyutto",
};
export type Group = keyof typeof groups;
export type SourceOption = NonNullable<Settings["source_options"]>[string];
export type Snapshot = { revision: number; settings: Settings };

export function useSourceSettings(group: Ref<Group>) {
  const cache = useQueryClient(),
    toast = useToast(),
    saving = ref(false);
  const query = useQuery({
    enabled: useSessionEnabled(),
    queryKey: ["settings"],
    queryFn: () => request<Snapshot>("/settings"),
  });
  const order = computed(() => {
    const settings = query.data.value?.settings;
    return (
      (group.value === "normal"
        ? settings?.sources
        : settings?.source_orders?.[group.value]) ?? []
    );
  });
  async function update(base: Snapshot, settings: Settings, message: string) {
    if (saving.value) return;
    saving.value = true;
    try {
      await cache.cancelQueries({ queryKey: ["settings"] });
      const result = await request<Snapshot>("/settings", {
        method: "PUT",
        body: JSON.stringify({ revision: base.revision, settings }),
      });
      cache.setQueryData(["settings"], result);
      void cache.invalidateQueries({ queryKey: ["sources"] });
      toast.success(message);
      return result;
    } catch (cause) {
      if (cause instanceof ApiError && cause.status === 409) {
        await query.refetch();
        throw new Error("设置已在其他位置更新，请核对最新配置后重试。");
      }
      throw cause;
    } finally {
      saving.value = false;
    }
  }
  async function setOrder(next: string[], message: string) {
    const base = query.data.value;
    if (!base || saving.value) return;
    const settings = { ...base.settings };
    if (group.value === "normal") settings.sources = next;
    else if (settings.source_orders)
      settings.source_orders = {
        ...settings.source_orders,
        [group.value]: next,
      };
    else {
      toast.error("核心服务缺少来源分组配置。");
      return;
    }
    try {
      await update(base, settings, message);
    } catch (cause) {
      toast.failed("保存来源配置", cause);
    }
  }
  function toggle(id: string) {
    const enabled = order.value.includes(id);
    return setOrder(
      enabled ? order.value.filter((s) => s !== id) : [...order.value, id],
      `${groups[group.value]}已${enabled ? "停用" : "启用"} ${id}。`,
    );
  }
  function move(id: string, target: string) {
    const next = [...order.value],
      from = next.indexOf(id),
      to = next.indexOf(target);
    if (from < 0 || to < 0 || from === to) return;
    next.splice(from, 1);
    next.splice(to, 0, id);
    return setOrder(
      next,
      `${id} 已移至${groups[group.value]}第 ${to + 1} 位。`,
    );
  }
  function saveOption(base: Snapshot, id: string, option: SourceOption) {
    return update(
      base,
      {
        ...base.settings,
        source_options: { ...base.settings.source_options, [id]: option },
      },
      `${id} 的请求设置已保存。`,
    );
  }
  return { query, order, saving, toggle, move, saveOption };
}
