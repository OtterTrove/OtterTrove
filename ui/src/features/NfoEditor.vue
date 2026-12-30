<script setup lang="ts">
import { ref, computed, nextTick, watch, onBeforeUnmount } from "vue";
import { useQueryClient } from "@tanstack/vue-query";
import { request, type NfoRule } from "../api";
import { usePreferences } from "../preferences";
import { useToast } from "../toast";
import { newIntentKey } from "../intent";
import NfoValue from "./NfoValue.vue";
import AppIcon from "../components/AppIcon.vue";
const props = defineProps<{ id: string }>();
type Values = Record<string, string | string[] | null>;
type FileInfo = {
  name: string;
  digest: string;
  fields: Values;
  error?: string;
};
type Data = {
  primary: string;
  directory: string;
  revision: number;
  rules: NfoRule[];
  files: FileInfo[];
};
type Suggestion = NfoRule & { selected: boolean };
type Entry = { origin: number | null; value: string; id: string };
const names: Record<string, string> = {
  title: "标题",
  ori_title: "原标题",
  plot: "简介",
  publish_date: "发行日期",
  producer: "片商",
  publisher: "发行商",
  serial: "系列",
  score: "评分",
  runtime: "时长（分钟）",
  genre: "类别",
  output_tags: "标签",
  actress: "演员",
  director: "导演",
};
const lists: Record<string, string> = {
  genre: "genre",
  output_tags: "tag",
  actress: "actor",
  director: "director",
};
const scalar = Object.keys(names).filter((k) => !lists[k]);
const fields = ref<Record<string, string>>({}),
  entries = ref<Record<string, Entry[]>>({});
const data = ref<Data>(),
  dialog = ref<HTMLDialogElement>(),
  discard = ref<HTMLDialogElement>();
const loading = ref(false),
  saving = ref(false),
  error = ref(""),
  confirm = ref(false),
  sync = ref(false),
  remember = ref(false);
const suggestions = ref<Suggestion[]>([]),
  saved = ref(false),
  rulesFailed = ref(false),
  failures = ref<string[]>([]);
const prefs = usePreferences(),
  toast = useToast(),
  cache = useQueryClient();
const url = "/library-movies/" + props.id + "/nfo";
const primary = computed(() =>
  data.value?.files.find((f) => f.name === data.value?.primary),
);
const targets = computed(
  () =>
    data.value?.files.filter(
      (f) => !f.error && (sync.value || f.name === data.value?.primary),
    ) ?? [],
);
const extras = computed(
  () => data.value?.files.filter((f) => f.name !== data.value?.primary) ?? [],
);
const changes = computed(() => {
  const out: Values = {};
  if (!primary.value?.fields) return out;
  for (const k in names) {
    const value = lists[k]
      ? entries.value[k].map((r) => r.value.trim()).filter(Boolean)
      : fields.value[k].trim();
    if (
      JSON.stringify(value) !==
      JSON.stringify(primary.value.fields[k] ?? (lists[k] ? [] : ""))
    )
      out[k] = value;
  }
  return out;
});
const dirty = computed(
  () => !!Object.keys(changes.value).length && !saved.value,
);
const emit = defineEmits<{ dirty: [value: boolean] }>();
watch([dirty,saving], ([changed,pending]) => emit("dirty", changed && !pending));
onBeforeUnmount(() => emit("dirty", false));
const chosen = computed(() =>
  suggestions.value.filter((s) => s.selected && !identical(s)),
);
const values = (v: Values[string]) =>
  Array.isArray(v) ? v.join("、") || "空" : v || "空";
function entry(value = "", origin: number | null = null) {
  return { value, origin, id: newIntentKey() };
}
async function open() {
  if (loading.value || saving.value || (data.value && error.value)) {
    if (!dialog.value?.open) dialog.value?.showModal();
    return;
  }
  data.value = undefined;
  confirm.value = false;
  saved.value = false;
  rulesFailed.value = false;
  failures.value = [];
  error.value = "";
  loading.value = true;
  sync.value = prefs.syncNfo;
  remember.value = false;
  if (!dialog.value?.open) dialog.value?.showModal();
  try {
    const next = await request<Data>(url);
    const main = next.files.find((f) => f.name === next.primary);
    if (!main?.fields)
      throw new Error(main?.error || "没有可编辑的 NFO，请重新刮削。");
    for (const k of scalar) fields.value[k] = String(main.fields[k] ?? "");
    for (const k in lists)
      entries.value[k] = ((main.fields[k] as string[]) ?? []).map((s, i) =>
        entry(s, i),
      );
    data.value = next;
  } catch (e) {
    error.value = (e as Error).message;
  } finally {
    loading.value = false;
  }
}
function close() {
  if (saving.value) return dialog.value?.close();
  if (dirty.value) discard.value?.showModal();
  else dialog.value?.close();
}
function existing(s: NfoRule) {
  return data.value?.rules.find(
    (r) =>
      r.scope === s.scope &&
      r.source.trim().toLowerCase() === s.source.trim().toLowerCase(),
  );
}
function identical(s: Suggestion) {
  const r = existing(s);
  return (
    r?.enabled &&
    r.action === s.action &&
    (s.action === "remove" || r.target.trim() === s.target)
  );
}
function review() {
  error.value = "";
  suggestions.value = [];
  for (const key of ["genre", "output_tags"]) {
    const before = primary.value!.fields[key] as string[];
    const after = changes.value[key] as string[] | undefined;
    if (!after) continue;
    before.forEach((source, i) => {
      const target =
        entries.value[key].find((r) => r.origin === i)?.value.trim() ?? "";
      if (after.includes(source) || source === target) return;
      suggestions.value.push({
        id: newIntentKey(),
        source,
        target,
        action: target ? "replace" : "remove",
        scope: key === "genre" ? "genre" : "tag",
        enabled: true,
        selected: false,
      });
    });
  }
  confirm.value = true;
  void nextTick(() => dialog.value?.scrollTo(0, 0));
}
function back() {
  confirm.value = false;
  error.value = "";
  dialog.value?.scrollTo(0, 0);
}
async function save(add: boolean) {
  if (!data.value || saving.value) return;
  saving.value = true;
  error.value = "";
  const rules = add
    ? chosen.value.map(({ selected, ...r }) => ({
        ...r,
        id: existing(r)?.id ?? r.id,
      }))
    : [];
  try {
    if (
      new Set(rules.map((r) => r.scope + "|" + r.source.trim().toLowerCase()))
        .size !== rules.length
    ) {
      error.value = "同一范围内有重复的映射建议，请只选一条。";
      return;
    }
    const digests = Object.fromEntries(
      targets.value.map((f) => [f.name, f.digest]),
    );
    const origins = Object.fromEntries(
      Object.entries(entries.value).map(([k, rows]) => [
        k,
        rows.filter((r) => r.value.trim()).map((r) => r.origin),
      ]),
    );
    const res = await request<{
      updated: number;
      failures: string[];
      rules_error: string | null;
    }>(url, {
      method: "PATCH",
      body: JSON.stringify({
        directory: data.value.directory,
        primary: data.value.primary,
        digests,
        origins,
        fields: saved.value ? {} : changes.value,
        revision: data.value.revision,
        rules,
      }),
    });
    if (!saved.value) {
      if (extras.value.length && remember.value) prefs.syncNfo = sync.value;
      failures.value = res.failures;
    }
    saved.value = true;
    rulesFailed.value = !!res.rules_error;
    void cache.invalidateQueries({ queryKey: ["library-movies"] });
    void cache.invalidateQueries({ queryKey: ["library-movie", props.id] });
    void cache.invalidateQueries({ queryKey: ["settings"] });
    if (res.rules_error) {
      error.value = "NFO 已保存，映射未保存。" + res.rules_error;
      const latest = await request<Data>(url);
      data.value.revision = latest.revision;
      data.value.rules = latest.rules;
      for (const s of suggestions.value) s.selected = false;
    } else if (failures.value.length) {
      error.value = rules.length
        ? "已保存主 NFO 和映射，部分操作未完成。"
        : "已保存主 NFO，部分操作未完成。";
    } else {
      dialog.value?.close();
      toast.success(rules.length ? "已保存 NFO 和字段映射。" : "已保存 NFO。");
    }
  } catch (e) {
    error.value = (e as Error).message;
  } finally {
    saving.value = false;
    if (!dialog.value?.open && error.value) toast.error([error.value,...failures.value].join("；"));
  }
}
defineExpose({ open });
</script>
<template>
  <dialog
    ref="dialog"
    class="confirm-dialog editor"
    aria-labelledby="nfo-title"
    @close="!saving && (data = undefined)"
    @cancel.prevent="close"
  >
    <h2 id="nfo-title">{{ confirm ? "核对 NFO 修改" : "编辑 NFO" }}</h2>
    <progress v-if="loading || saving" :aria-label="saving?'保存 NFO':'读取 NFO'"/>
    <p v-if="loading">正在读取 NFO…</p>
    <template v-if="data">
      <p class="muted small">{{ data.directory }} · {{ data.primary }}</p>
      <form v-if="!confirm" @submit.prevent="review">
        <div class="grid">
          <label
            v-for="k in scalar"
            :key="k"
            :class="{ wide: ['plot', 'title', 'ori_title'].includes(k) }"
            >{{ names[k] }}
            <textarea v-if="k === 'plot'" rows="4" v-model="fields[k]" />
            <input
              v-else
              v-model="fields[k]"
              :inputmode="
                k === 'score' ? 'decimal' : k === 'runtime' ? 'numeric' : 'text'
              "
            />
          </label>
        </div>
        <div class="grid lists">
          <section v-for="(field, key) in lists" :key="key">
            <div class="row">
              <h3>{{ names[key] }}</h3>
              <button
                type="button"
                class="text-action"
                @click="entries[key].push(entry())"
              >
                添加{{ names[key] }}
              </button>
            </div>
            <div v-for="(item, i) in entries[key]" :key="item.id" class="row">
              <NfoValue
                v-model="item.value"
                :field="field"
                :aria-label="names[key] + ' ' + (i + 1)"
                :placeholder="names[key]"
                required
              />
              <button
                type="button"
                class="icon-button"
                :aria-label="'移除' + names[key] + ' ' + (i + 1)"
                @click="entries[key].splice(i, 1)"
              >
                <AppIcon name="close" />
              </button>
            </div>
          </section>
        </div>
        <section v-if="extras.length" class="options">
          <label class="checkbox-label"
            ><input type="checkbox" v-model="sync" />同步修改到其他 NFO 文件（{{
              extras.filter((f) => !f.error).length
            }}
            个）</label
          >
          <label class="checkbox-label"
            ><input type="checkbox" v-model="remember" />记住我的选项</label
          >
          <p
            class="text-danger"
            v-for="f in extras.filter((x) => x.error)"
            :key="f.name"
          >
            跳过 {{ f.name }} · {{ f.error }}
          </p>
        </section>
        <div class="dialog-actions footer">
          <button type="button" @click="close">取消</button
          ><button class="primary" :disabled="!dirty">核对修改</button>
        </div>
      </form>
      <template v-else>
        <section v-for="file in targets" :key="file.name" class="file">
          <h3>{{ file.name }}</h3>
          <div v-for="(v, k) in changes" :key="k" class="difference">
            <strong>{{ names[k] }}</strong
            ><span>{{ values(file.fields[k]) }}</span
            ><span>→</span><span>{{ values(v) }}</span>
          </div>
        </section>
        <section
          v-if="suggestions.length && (!saved || rulesFailed)"
          class="options"
        >
          <h3>是否将这些修改添加到字段映射？</h3>
          <p>所选规则将用于今后生成的 NFO。</p>
          <div v-for="s in suggestions" :key="s.id" class="suggest">
            <label class="checkbox-label"
              ><input
                type="checkbox"
                v-model="s.selected"
                :disabled="identical(s) || saving"
              />{{ s.source }} → {{ s.target || "移除" }}</label
            >
            <select
              v-model="s.scope"
              aria-label="建议应用范围"
              :disabled="saving"
              @change="s.selected = false"
            >
              <option value="both">类别和标签</option>
              <option value="genre">仅类别</option>
              <option value="tag">仅标签</option>
            </select>
            <small v-if="existing(s)">{{
              identical(s)
                ? "已有相同映射"
                : "勾选将替换现有规则 " +
                  existing(s)!.source +
                  " → " +
                  (existing(s)!.action === "remove"
                    ? "移除"
                    : existing(s)!.target)
            }}</small>
          </div>
        </section>
        <p v-if="!saved" class="muted">只写入以上字段，不创建备份。</p>
        <p
          v-for="failure in failures"
          :key="failure"
          role="alert"
          class="feedback error"
        >
          {{ failure }}
        </p>
      </template>
    </template>
    <p v-if="error" class="feedback error" role="alert">{{ error }}</p>
    <div v-if="confirm || !data" class="dialog-actions footer">
      <button v-if="saving" @click="close">后台继续保存</button>
      <button v-else @click="confirm && !saved ? back() : close()">
        {{ confirm && !saved ? "返回编辑" : "关闭" }}
      </button>
      <button v-if="!data && !loading" @click="open">重试</button>
      <button
        v-if="confirm && !saved"
        :class="{ primary: !chosen.length }"
        :disabled="saving"
        @click="save(false)"
      >
        {{ suggestions.length ? "仅保存 NFO" : "保存 NFO" }}
      </button>
      <button
        v-if="chosen.length && (!saved || rulesFailed)"
        class="primary"
        :disabled="saving"
        @click="save(true)"
      >
        {{ saved ? "重试保存映射" : "保存并添加映射" }}
      </button>
    </div>
  </dialog>
  <dialog ref="discard" class="confirm-dialog" aria-label="放弃修改">
    <h2>放弃未保存的修改？</h2>
    <p>关闭后将丢弃本次编辑的内容。</p>
    <div class="dialog-actions">
      <button @click="discard?.close()">继续编辑</button
      ><button
        class="primary"
        @click="
          discard?.close();
          dialog?.close();
        "
      >
        放弃修改
      </button>
    </div>
  </dialog>
</template>
<style scoped>
dialog.editor {
  width: 760px;
  padding: 22px 24px 0;
  overflow-wrap: anywhere;
  max-height: 88dvh;
  overscroll-behavior: contain;
}
.editor p {
  margin: 10px 0 16px;
}
.editor h3 {
  font-size: 16px;
}
.grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 14px 20px;
}
.grid label {
  display: grid;
  gap: 6px;
  min-width: 0;
}
.grid :is(input, textarea) {
  min-width: 0;
  width: 100%;
}
.wide {
  grid-column: 1/-1;
}
.row,
.options label,
.suggest {
  display: flex;
  align-items: center;
  gap: 10px;
}
.row {
  justify-content: space-between;
  margin-bottom: 6px;
}
.options,
.lists,
.file {
  padding-top: 16px;
  margin-top: 16px;
  border-top: 1px solid var(--border);
}
.options label {
  flex-direction: row;
  padding: 6px 0;
}
.suggest {
  justify-content: space-between;
  flex-wrap: wrap;
  margin: 6px 0;
}
.suggest select {
  width: auto;
}
.suggest small {
  width: 100%;
  color: var(--warning);
}
.difference {
  display: grid;
  grid-template-columns: 86px 1fr 18px 1fr;
  gap: 8px;
  margin: 12px 0;
}
.difference span:first-of-type {
  color: var(--muted);
}
.difference span:last-child {
  color: var(--success);
}
.footer {
  position: sticky;
  bottom: 0;
  padding: 16px 0;
  background: var(--surface);
  border-top: 1px solid var(--border);
  margin-top: 18px;
}
@media (max-width: 600px) {
  dialog.editor {
    padding: 16px 14px 0;
  }
  .grid {
    grid-template-columns: minmax(0, 1fr);
  }
  .difference {
    grid-template-columns: 1fr 18px 1fr;
  }
  .difference strong {
    grid-column: 1/-1;
  }
  .footer {
    gap: 6px;
  }
}
</style>
