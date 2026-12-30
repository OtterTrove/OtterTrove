<script setup lang="ts">
import { nextTick, ref } from "vue";
import { useQuery } from "@tanstack/vue-query";
import {
  request,
  type MediaLibrary,
  type OutputRule,
  type RuleField,
} from "../api";
import { useSessionEnabled } from "../session";
import DirectoryField from "../components/DirectoryField.vue";
import AppSelect from "../components/AppSelect.vue";
import AppIcon from "../components/AppIcon.vue";
import SettingsPanelHeader from "../components/SettingsPanelHeader.vue";

defineProps<{ desktop: boolean; local: boolean }>();
const rules = defineModel<OutputRule[]>({ required: true });
const sessionEnabled = useSessionEnabled();
const libraries = useQuery({
  enabled: sessionEnabled,
  queryKey: ["media-libraries"],
  queryFn: () => request<MediaLibrary[]>("/media-libraries"),
});
const fields: { value: RuleField; label: string }[] = [
  { value: "tag", label: "标签" },
  { value: "genre", label: "类别" },
  { value: "actor", label: "演员" },
  { value: "year", label: "发行年份" },
  { value: "publisher", label: "发行商" },
  { value: "producer", label: "片商" },
  { value: "series", label: "系列" },
];
const open = ref<OutputRule>();
const editorName = ref<HTMLInputElement[]>([]);
const dragged = ref<number>();
const ids = new WeakMap<OutputRule, number>();
let nextId = 0;
function key(rule: OutputRule) {
  if (!ids.has(rule)) ids.set(rule, nextId++);
  return ids.get(rule)!;
}
async function add() {
  rules.value.push({
    name: "",
    enabled: true,
    mode: "all",
    conditions: [{ field: "tag", value: "" }],
    path: "",
  });
  open.value = rules.value.at(-1);
  await nextTick();
  editorName.value[0]?.focus();
}
function move(from: number, to: number) {
  if (from === to || from < 0 || to < 0 || to >= rules.value.length) return;
  const [rule] = rules.value.splice(from, 1);
  rules.value.splice(to, 0, rule);
}
function drop(to: number) {
  if (dragged.value !== undefined) move(dragged.value, to);
  dragged.value = undefined;
}
</script>

<template>
  <section class="rules-settings">
    <SettingsPanelHeader title="输出规则" icon="list">
      <button class="primary" type="button" @click="add">
        <AppIcon name="plus" />添加规则
      </button>
    </SettingsPanelHeader>
    <p v-if="rules.length" class="settings-help">
      按优先级采用首条命中的规则。未命中时使用默认媒体库。
    </p>
    <ol v-if="rules.length" class="output-rules" aria-label="规则优先级">
      <li
        v-for="(rule, index) in rules"
        :key="key(rule)"
        class="output-rule"
        :class="{ 'is-open': open === rule }"
        @dragover.prevent
        @drop.prevent="drop(index)"
      >
        <div class="rule-header">
          <span
            class="rule-order"
            draggable="true"
            :title="'优先级 ' + (index + 1)"
            @dragstart="
              dragged = index;
              $event.dataTransfer?.setData('text/plain', String(index));
            "
            @dragend="dragged = undefined"
            >{{ index + 1 }}</span
          >
          <button
            type="button"
            class="text-action rule-title"
            :aria-expanded="open === rule"
            :aria-controls="'output-rule-' + key(rule)"
            @click="open = open === rule ? undefined : rule"
          >
            <span>{{ rule.name.trim() || "未命名规则" }}</span>
            <AppIcon name="chevron-down" />
          </button>
          <div class="rule-actions">
            <label class="checkbox-label">
              <input v-model="rule.enabled" type="checkbox" /><span>启用</span>
            </label>
            <button
              type="button"
              :aria-label="`将规则 ${index + 1} 上移`"
              :disabled="index === 0"
              @click="move(index, index - 1)"
            >
              上移
            </button>
            <button
              type="button"
              :aria-label="`将规则 ${index + 1} 下移`"
              :disabled="index === rules.length - 1"
              @click="move(index, index + 1)"
            >
              下移
            </button>
            <button
              type="button"
              class="rule-remove"
              @click="rules.splice(index, 1)"
            >
              删除
            </button>
          </div>
        </div>
        <p v-if="open !== rule && rule.path" class="path rule-path" dir="auto">
          {{ rule.path }}
        </p>
        <div :id="'output-rule-' + key(rule)" :hidden="open !== rule">
          <div v-if="open === rule" class="rule-editor">
            <div class="rule-fields">
              <label
                >规则名称<input ref="editorName" v-model="rule.name" required
              /></label>
              <label
                >匹配方式<AppSelect
                  v-model="rule.mode"
                  label="匹配方式"
                  :options="[
                    { value: 'all', label: '全部满足' },
                    { value: 'any', label: '满足任一' },
                  ]"
              /></label>
            </div>
            <div class="rule-conditions">
              <h3 class="settings-group-title">匹配条件</h3>
              <div
                v-for="(condition, i) in rule.conditions"
                :key="i"
                class="rule-condition"
              >
                <AppSelect
                  v-model="condition.field"
                  :label="`条件 ${i + 1} 字段`"
                  :options="fields"
                />
                <input
                  v-model="condition.value"
                  :aria-label="`条件 ${i + 1} 匹配值`"
                  :placeholder="
                    condition.field === 'year' ? '例如 2025' : '匹配值'
                  "
                  required
                />
                <button
                  type="button"
                  :disabled="rule.conditions.length === 1"
                  :aria-label="`移除条件 ${i + 1}`"
                  @click="rule.conditions.splice(i, 1)"
                >
                  移除
                </button>
              </div>
              <button
                type="button"
                class="text-action"
                @click="rule.conditions.push({ field: 'tag', value: '' })"
              >
                添加条件
              </button>
            </div>
            <div class="rule-destination">
              <AppSelect
                v-if="libraries.data.value?.length"
                label="从媒体库选择输出目录"
                :model-value="''"
                :options="[
                  { value: '', label: '从媒体库选择目录' },
                  ...libraries.data.value.map((lib) => ({
                    value: lib.path,
                    label: lib.name,
                  })),
                ]"
                @update:model-value="
                  rule.path = $event ? String($event) : rule.path
                "
              />
              <DirectoryField
                v-model="rule.path"
                label="输出目录"
                :desktop="desktop"
                :local="local"
              />
            </div>
          </div>
        </div>
      </li>
    </ol>
    <div v-else class="settings-empty">
      <AppIcon name="list" />
      <p>尚未设置输出规则。整理时使用默认媒体库。</p>
    </div>
  </section>
</template>

<style scoped>
.rules-settings {
  display: grid;
  gap: var(--space-4);
  min-width: 0;
}
.rules-settings > .settings-panel-header,
.output-rules {
  margin: 0;
}
.output-rules {
  padding: 0;
  list-style: none;
  border: 1px solid var(--hairline);
  border-radius: var(--radius-sm);
}
.output-rule {
  padding: var(--space-3) var(--space-4);
}
.output-rule + .output-rule {
  border-block-start: 1px solid var(--hairline);
}
.output-rule.is-open {
  background: var(--subtle);
}
.rule-header {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  column-gap: var(--space-3);
  row-gap: var(--space-2);
  min-width: 0;
}
.rule-actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-2);
  align-items: center;
  margin-inline-start: auto;
}
.rule-actions .checkbox-label {
  gap: var(--space-2);
  min-height: var(--control-h);
  padding-inline: var(--space-2);
  white-space: nowrap;
  cursor: pointer;
}
.rule-actions input {
  margin: 0;
}
.rule-title {
  justify-content: flex-start;
  text-align: start;
  max-width: calc(100% - 2.5rem);
  min-width: 0;
  font-weight: var(--weight-semibold);
}
.rule-title span {
  overflow-wrap: anywhere;
}
.rule-title .app-icon {
  flex-shrink: 0;
}
.rule-title[aria-expanded="true"] .app-icon {
  transform: rotate(180deg);
}
.rule-order {
  cursor: grab;
  min-width: 1.8em;
  padding-inline: var(--space-2);
  text-align: center;
  border: 1px solid var(--hairline);
  border-radius: var(--radius-sm);
  background: var(--surface);
  color: var(--text);
}
.rule-remove:enabled:hover {
  background: var(--danger-soft);
  border-color: var(--danger);
  color: var(--danger);
}
.rule-editor {
  display: grid;
  gap: var(--space-5);
  margin-top: var(--space-4);
  border-block-start: 1px solid var(--hairline);
  padding-block: var(--space-4) var(--space-2);
}
.rule-fields {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 12rem), 1fr));
  gap: var(--space-3);
}
.rule-conditions,
.rule-destination {
  display: grid;
  gap: var(--space-3);
}
.rule-conditions > .text-action,
.rule-destination > .app-select {
  justify-self: start;
  max-width: 100%;
}
.rule-condition {
  display: grid;
  grid-template-columns: minmax(0, min(42%, 9rem)) minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--space-2);
}
.rule-condition input {
  min-width: 0;
}
.rule-path {
  margin-top: var(--space-2);
  padding-inline-start: var(--space-7);
  overflow-wrap: anywhere;
}
@container settings-panel (max-width: 37rem) {
  .rule-actions {
    flex-basis: 100%;
    margin-inline-start: 0;
  }
}
@container settings-panel (max-width: 24rem) {
  .rule-condition {
    grid-template-columns: minmax(0, 1fr) auto;
  }
  .rule-condition > .app-select {
    grid-column: 1 / -1;
  }
}
</style>
