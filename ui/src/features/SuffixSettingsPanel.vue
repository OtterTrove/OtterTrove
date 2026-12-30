<script setup lang="ts">
import { ref, watch, nextTick } from "vue";
import { request } from "../api";
import type { components } from "../generated/api";
import AppIcon from "../components/AppIcon.vue";
import RuleValueList from "../components/RuleValueList.vue";
type Schema = components["schemas"];
const config = defineModel<Schema["SuffixSettings"]>({ required: true });
const props = defineProps<{ ignored: string[]; nfo: boolean }>();
const filename = ref("ABC-123_uc.mp4"),
  result = ref<Schema["SuffixPreview"]>(),
  error = ref(""),
  busy = ref(false);
let sequence = 0;
watch(
  [filename, config, () => props.ignored, () => props.nfo],
  () => {
    sequence++;
    busy.value = false;
    result.value = undefined;
    error.value = "";
  },
  { deep: true, flush: "sync" },
);
async function preview() {
  const id = ++sequence;
  error.value = "";
  result.value = undefined;
  busy.value = true;
  try {
    const value = await request<Schema["SuffixPreview"]>(
      "/settings/suffix-preview",
      {
        method: "POST",
        body: JSON.stringify({
          filename: filename.value,
          suffix: config.value,
          ignored_identifier_patterns: props.ignored,
        }),
      },
    );
    if (id === sequence) result.value = value;
  } catch (e) {
    if (id === sequence)
      error.value = e instanceof Error ? e.message : String(e);
  } finally {
    if (id === sequence) busy.value = false;
  }
}
const open = ref<number>(),
  addButton = ref<HTMLButtonElement>();
const issue = ref<{ index: number; message: string }>();
watch(
  config,
  () => {
    issue.value = undefined;
  },
  { deep: true, flush: "sync" },
);
function toggle(index: number) {
  open.value = open.value === index ? undefined : index;
}
async function add() {
  config.value.rules.push({
    enabled: true,
    standard: "",
    aliases: [],
    genres: [],
    tags: [],
  });
  open.value = config.value.rules.length - 1;
  await nextTick();
  document.getElementById("standard-" + open.value)?.focus();
}
async function remove(i: number) {
  config.value.rules.splice(i, 1);
  open.value = undefined;
  await nextTick();
  (
    document.getElementById(
      "suffix-row-" + Math.min(i, config.value.rules.length - 1),
    ) ?? addButton.value
  )?.focus();
}
function showIssue(message: string) {
  const match = /第\s*(\d+)\s*行/.exec(message);
  if (!match) return false;
  const index = Number(match[1]) - 1;
  if (!config.value.rules[index]) return false;
  issue.value = { index, message };
  open.value = index;
  nextTick(() => document.getElementById("suffix-issue")?.focus());
  return true;
}
defineExpose({ showIssue });
const ids = new WeakMap<object, number>();
let sequenceKey = 0;
function key(rule: object) {
  if (!ids.has(rule)) ids.set(rule, ++sequenceKey);
  return ids.get(rule);
}
</script>
<template>
  <section class="suffix-settings">
    <div class="settings-option-list">
      <label class="settings-option"
        ><span class="settings-option-copy"
          ><strong>保留识别到的后缀</strong
          ><small id="keep-desc"
            >整理时将 _uc 等别名写为标准后缀 -UC。仅写元数据时保持原名。</small
          ></span
        ><input
          type="checkbox"
          v-model="config.keep"
          aria-label="保留识别到的后缀"
          aria-describedby="keep-desc"
      /></label>
      <label class="settings-option"
        ><span class="settings-option-copy"
          ><strong>将后缀映射写入 NFO</strong
          ><small id="nfo-desc"
            >追加规则中的类别和标签。关闭后仍保留来源类别和全局输出。</small
          ></span
        ><input
          type="checkbox"
          v-model="config.write_nfo"
          aria-label="将后缀映射写入 NFO"
          aria-describedby="nfo-desc"
      /></label>
    </div>
    <div class="trial settings-field">
      <label for="suffix-filename">文件名试算</label>
      <div class="trial-input">
        <input
          id="suffix-filename"
          v-model="filename"
          spellcheck="false"
          @keydown.enter.prevent="
            !$event.isComposing && filename.trim() && preview()
          "
        /><button
          type="button"
          :disabled="busy || !filename.trim()"
          @click="preview"
        >
          {{ busy ? "试算中…" : "试算当前规则" }}
        </button>
      </div>
      <p v-if="error" role="alert" class="text-danger">{{ error }}</p>
      <dl v-if="result" class="result" aria-live="polite">
        <div>
          <dt>番号</dt>
          <dd>{{ result.identifier || "未识别" }}</dd>
        </div>
        <div>
          <dt>分碟号</dt>
          <dd>{{ result.disc ?? "无" }}</dd>
        </div>
        <div>
          <dt>标准后缀</dt>
          <dd>{{ result.standard || "未命中" }}</dd>
        </div>
        <div>
          <dt>追加类别</dt>
          <dd>{{ (nfo && result.genres.join("、")) || "无" }}</dd>
        </div>
        <div>
          <dt>追加标签</dt>
          <dd>{{ (nfo && result.tags.join("、")) || "无" }}</dd>
        </div>
      </dl>
    </div>
    <section class="rules" aria-labelledby="suffix-rules-heading">
      <header>
        <h3 id="suffix-rules-heading">
          识别规则 <small>{{ config.rules.length }}</small>
        </h3>
        <button type="button" ref="addButton" @click="add">
          <AppIcon name="plus" />添加规则
        </button>
      </header>
      <div v-if="config.rules.length" class="columns" aria-hidden="true">
        <span>标准后缀</span><span>NFO 映射</span><span>状态</span>
      </div>
      <div
        v-for="(r, i) in config.rules"
        :key="key(r)"
        class="rule"
        :class="{ active: open === i }"
      >
        <button
          type="button"
          class="rule-row"
          :id="'suffix-row-' + i"
          :aria-expanded="open === i"
          :aria-controls="'suffix-editor-' + i"
          @click="toggle(i)"
        >
          <strong>{{ r.standard || "新规则" }}</strong
          ><span class="mapping">{{
            [...r.genres, ...r.tags].join("、") || "无映射"
          }}</span
          ><small>{{ r.enabled ? "启用" : "停用" }}</small
          ><AppIcon name="chevron-down" />
        </button>
        <div :id="'suffix-editor-' + i" :hidden="open !== i">
          <div v-if="open === i" class="editor">
            <p
              v-if="issue?.index === i"
              id="suffix-issue"
              tabindex="-1"
              role="alert"
              class="text-danger"
            >
              {{ issue.message }}
            </p>
            <section>
              <h4>文件名匹配</h4>
              <div class="match-fields">
                <label :for="'standard-' + i"
                  >标准后缀<input
                    :id="'standard-' + i"
                    required
                    v-model="r.standard"
                    placeholder="-UC"
                    spellcheck="false"
                /></label>
                <RuleValueList v-model="r.aliases" label="识别别名" />
              </div>
            </section>
            <section>
              <h4>
                NFO 映射
                <small v-if="!nfo || !config.write_nfo">当前不写入</small>
              </h4>
              <div class="metadata-fields">
                <RuleValueList v-model="r.genres" label="类别" /><RuleValueList
                  v-model="r.tags"
                  label="标签"
                />
              </div>
            </section>
            <footer>
              <label class="checkbox-label"
                ><input type="checkbox" v-model="r.enabled" />启用此规则</label
              ><button type="button" class="quiet delete" @click="remove(i)">
                删除此规则
              </button>
            </footer>
          </div>
        </div>
      </div>
      <p v-if="!config.rules.length" class="settings-empty">
        没有识别规则。保存后不会识别任何后缀。
      </p>
    </section>
  </section>
</template>
<style scoped>
.suffix-settings {
  display: grid;
  gap: var(--space-7);
  min-width: 0;
  container-type: inline-size;
}
.suffix-settings :is(h2, h3, h4, p, dl, dd) {
  margin: 0;
}
.trial {
  background: var(--subtle);
  border: 1px solid var(--hairline);
  border-radius: var(--radius-sm);
  padding: var(--space-4);
}
.trial > label,
h3 {
  font-size: var(--text-md);
  font-weight: 600;
}
.trial-input {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  gap: 0.5rem;
}
.trial-input input,
.match-fields label > input,
.rule-row strong {
  font-family: var(--font-mono);
}
.result {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 6rem), 1fr));
  gap: var(--space-3) var(--space-4);
  border-block-start: 1px solid var(--hairline);
  padding-block-start: var(--space-3);
}
.result dt,
.columns,
.rule-row small,
h3 small,
h4 small {
  color: var(--muted);
  font-size: var(--text-xs);
  font-weight: 400;
}
.result dd {
  overflow-wrap: anywhere;
}
.rules header,
.editor footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 0.75rem;
}
.rules header {
  margin-bottom: 0.75rem;
}
.rules header button {
  display: inline-flex;
  align-items: center;
  gap: 0.35rem;
}
.rules header svg,
.rule-row svg {
  width: var(--icon-sm);
  height: var(--icon-sm);
}
h3 small {
  margin-inline-start: 0.3rem;
  font-variant-numeric: tabular-nums;
}
.columns,
.rule-row {
  display: grid;
  grid-template-columns: minmax(6rem, 1fr) minmax(0, 2fr) 2.4rem 1rem;
  gap: 0.5rem;
  align-items: center;
  text-align: start;
  padding-inline: 0.75rem;
}
.columns {
  padding-block: 0.4rem;
  background: var(--subtle);
  border-block: 1px solid var(--hairline);
}
.rule {
  border-bottom: 1px solid var(--hairline);
}
button.rule-row {
  width: 100%;
  min-height: var(--touch-h);
  border: 0;
  border-radius: 0;
  background: transparent;
  color: var(--text);
  margin: 0;
}
.rule-row:hover,
.active > .rule-row {
  background: var(--subtle);
}
.rule-row:focus-visible {
  outline-offset: -2px;
}
.rule-row strong,
.mapping {
  overflow-wrap: anywhere;
}
.mapping {
  font-size: var(--text-sm);
  color: var(--muted);
}
.rule-row svg {
  transform: rotate(-90deg);
  color: var(--muted);
}
.active > .rule-row {
  box-shadow: inset 2px 0 var(--primary);
}
.active > .rule-row svg {
  transform: none;
}
.editor {
  display: grid;
  gap: 1rem;
  background: var(--subtle);
  padding: 0.8rem 1rem 0.3rem;
  border-top: 1px solid var(--hairline);
}
.match-fields > label {
  display: grid;
  gap: var(--space-2);
}
.match-fields > label input {
  min-height: var(--control-h);
  padding-block: var(--space-2);
}
.editor section {
  min-width: 0;
}
.editor h4 {
  font-size: var(--text-sm);
  margin-bottom: 0.5rem;
}
.match-fields,
.metadata-fields {
  display: grid;
  align-items: start;
  gap: 0.75rem;
  grid-template-columns: minmax(7rem, 1fr) minmax(0, 2fr);
}
.metadata-fields {
  grid-template-columns: repeat(2, minmax(0, 1fr));
}
.editor label,
.editor :deep(.chip-field label) {
  font-size: var(--text-sm);
  font-weight: 400;
}
.editor :deep(.chip-box) {
  padding: 0.25rem;
  min-height: var(--control-h);
}
.editor :deep(.entry-chip) {
  background: var(--subtle);
  border-color: var(--hairline);
  color: var(--text);
  font-family: inherit;
}
.editor :deep(.chip-box input) {
  width: 0;
  flex: 1 1 6rem;
  min-width: min(6rem, 100%);
  font-size: var(--text-sm);
}
.editor footer {
  border-top: 1px solid var(--hairline);
  padding-block: 0.25rem;
}
.delete {
  color: var(--danger);
}
@container (max-width: 32rem) {
  .match-fields,
  .metadata-fields {
    grid-template-columns: minmax(0, 1fr);
  }
  .match-fields label > input {
    max-width: 12rem;
  }
  .columns,
  .rule-row {
    grid-template-columns: minmax(4rem, 1fr) minmax(0, 1.35fr) 2rem 0.9rem;
    gap: 0.35rem;
    padding-inline: 0.4rem;
  }
  .editor {
    padding-inline: 0.6rem;
  }
}
@container (max-width: 19rem) {
  .trial-input {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
