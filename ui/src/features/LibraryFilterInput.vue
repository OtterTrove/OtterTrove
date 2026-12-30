<script setup lang="ts">
import { useQuery } from "@tanstack/vue-query";
import { computed, nextTick, ref, shallowRef, watch } from "vue";
import { request } from "../api";
import { useSessionEnabled } from "../session";
import AppIcon from "../components/AppIcon.vue";
import AppSelect from "../components/AppSelect.vue";
import {
  comparisonOptions,
  fieldGroups,
  filterFields,
  filterValue,
} from "./libraryFilterFields";
import LibraryFilterDate from "./LibraryFilterDate.vue";
import LibraryFilterSuggestions from "./LibraryFilterSuggestions.vue";
import LibraryFilterTokens from "./LibraryFilterTokens.vue";
import {
  expressionTokens,
  fieldByName,
  moveFilterCondition,
  parseFilterParts,
  quoteValue,
  reserved,
  separator,
  spaceBeforeFollowingToken,
  type FilterCondition,
} from "./libraryFilterExpression";

const props = defineProps<{
  id: string;
  libraryId: string;
  applied: string;
  invalid: boolean;
  describedBy?: string;
}>();
const model = defineModel<string>({ required: true });
const pending = defineModel<boolean>("pending", { required: true });
const input = ref<HTMLTextAreaElement>();
const firstField = ref<HTMLButtonElement>();
const tokensView = ref<InstanceType<typeof LibraryFilterTokens>>();
const preferText = ref(false);
const parts = computed(() => parseFilterParts(model.value));
const textMode = computed(() => preferText.value || !parts.value);
const quickInput = ref<HTMLInputElement>();
const dateInput = ref<InstanceType<typeof LibraryFilterDate>>();
const quickError = ref("");
const quickField = shallowRef<(typeof filterFields)[number]>();
const quickEdit = shallowRef<{
  expression: string;
  condition: FilterCondition;
}>();
const quickValue = ref("");
const relation = ref(":");
const present = computed(() => relation.value === "?");
const charCount = computed(() => Array.from(model.value).length);
const conditionCount = computed(
  () => parts.value?.filter((part) => part.kind === "condition").length,
);
const quickFocused = ref(false);
let fieldButton: HTMLButtonElement | undefined;
const caret = ref<number | null>(null);
const composing = ref(false);
const dismissed = ref(false);
const highlighted = ref(-1);
const sessionEnabled = useSessionEnabled();

const valueOperator = /^[：:=~]$/u;
const bareValue = (token: string) =>
  !!token && !separator.test(token[0]) && !reserved.test(token);

interface Completion {
  field: string;
  start: number;
  end: number;
  prefix: string;
}

function completionAt(
  expression: string,
  position: number,
): Completion | undefined {
  // Read from the start so operators inside quoted values cannot start a suggestion.
  const tokens = [...expression.matchAll(expressionTokens)];
  for (let i = 1; i < tokens.length; i++) {
    const op = tokens[i];
    if (!valueOperator.test(op[0]) || position <= op.index) continue;
    const field = fieldByName(tokens[i - 1][0]);
    if (!field?.suggest) continue;

    const next = tokens[i + 1];
    const raw = next?.[0] ?? "";
    const quoted = raw.startsWith('"');
    const hasValue = quoted || bareValue(raw);
    let end = hasValue ? next.index + raw.length : position;
    let following = i + (hasValue ? 2 : 1);
    // Allow a multiword search before the user has added the required quotes.
    while (
      !quoted &&
      hasValue &&
      bareValue(tokens[following]?.[0] ?? "") &&
      !valueOperator.test(tokens[following + 1]?.[0] ?? "")
    ) {
      end = tokens[following].index + tokens[following][0].length;
      following++;
    }
    if (
      position > (tokens[following]?.index ?? expression.length) ||
      raw === "?"
    )
      continue;
    if (!next || !hasValue)
      return { field: field.label, start: position, end: position, prefix: "" };

    const bodyStart = next.index + Number(quoted);
    const bodyEnd = end - Number(!!next.groups?.closed);
    const prefix = expression.slice(
      bodyStart,
      Math.max(bodyStart, Math.min(bodyEnd, position)),
    );
    // An unfinished quote can absorb the rest of the expression while typing.
    // Keep any text to the right of the caret in that case.
    if (quoted && !next.groups?.closed) end = Math.max(position, next.index);
    return {
      field: field.label,
      start: next.index,
      end,
      prefix: prefix.replace(/\\(["\\])/gu, "$1"),
    };
  }
}

const context = computed(() =>
  caret.value === null ||
  composing.value ||
  dismissed.value ||
  charCount.value > 512
    ? undefined
    : completionAt(model.value, caret.value),
);
const suggestionContext = computed(() => {
  if (composing.value || dismissed.value) return;
  if (!present.value && quickFocused.value && quickField.value?.suggest) {
    return { field: quickField.value.label, prefix: quickValue.value };
  }
  return context.value;
});
const quickDate = computed(
  () => quickField.value?.alias === "premiered" && !present.value,
);
const quickHasValue = computed(
  () =>
    !!quickField.value &&
    (present.value ||
      !!(
        quickDate.value ? quickValue.value.replace(/-/gu, "") : quickValue.value
      ).trim()),
);
watch([quickValue, relation], () => {
  quickError.value = "";
});
watch(quickHasValue, (hasValue) => {
  pending.value = hasValue;
});

const debounced = shallowRef<{
  libraryId: string;
  field: string;
  prefix: string;
}>();
watch(
  [suggestionContext, () => props.libraryId],
  ([current, libraryId], _, onCleanup) => {
    highlighted.value = -1;
    debounced.value = undefined;
    if (!current) return;
    const timer = setTimeout(() => {
      debounced.value = {
        libraryId,
        field: current.field,
        prefix: current.prefix.trim(),
      };
    }, 160);
    onCleanup(() => clearTimeout(timer));
  },
);

const choices = useQuery(
  computed(() => {
    const query = debounced.value;
    return {
      queryKey: [
        "library-movies",
        "filter-values",
        query?.libraryId,
        query?.field,
        query?.prefix,
      ],
      enabled: sessionEnabled.value && !!query,
      retry: false,
      queryFn: ({ signal }: { signal: AbortSignal }) => {
        if (!query) return Promise.resolve([]);
        const params = new URLSearchParams({
          field: query.field,
          q: query.prefix,
        });
        if (query.libraryId) params.set("library_id", query.libraryId);
        return request<string[]>("/library-filter-values?" + params, {
          signal,
        });
      },
    };
  }),
);
const suggestions = computed(() =>
  suggestionContext.value && debounced.value ? (choices.data.value ?? []) : [],
);
const suggestionStatus = computed(() => {
  if (!debounced.value || !suggestionContext.value || suggestions.value.length)
    return "";
  if (choices.isFetching.value) return "正在查找候选值…";
  if (choices.isError.value) return "候选值加载失败，可手动输入";
  return "没有匹配的候选值，可手动输入";
});
const listId = computed(() => props.id + "-values");
const optionId = (index: number) => listId.value + "-" + index;

function syncCaret() {
  const el = input.value;
  const position =
    el && document.activeElement === el && el.selectionStart === el.selectionEnd
      ? el.selectionStart
      : null;
  if (position !== caret.value) dismissed.value = false;
  caret.value = position;
}

function edit() {
  if (composing.value) return;
  dismissed.value = false;
  syncCaret();
}

async function openQuick(
  field: (typeof filterFields)[number],
  event: MouseEvent,
) {
  tokensView.value?.resetSelection();
  if (quickEdit.value || field !== quickField.value) {
    quickValue.value = "";
    relation.value = field.contains ? "~" : ":";
  }
  quickEdit.value = undefined;
  quickError.value = "";
  fieldButton = event.currentTarget as HTMLButtonElement;
  quickField.value = field;
  dismissed.value = false;
  await nextTick();
  focusQuick();
}

function focusQuick() {
  const field = dateInput.value ?? quickInput.value;
  if (field) field.focus();
  else document.getElementById(props.id + "-relation")?.focus();
  return field;
}

async function editCondition(
  condition: FilterCondition,
  button: HTMLButtonElement,
) {
  fieldButton = button;
  quickEdit.value = { expression: model.value, condition };
  quickField.value = condition.field;
  quickError.value = "";
  quickValue.value = condition.present ? "" : condition.value;
  relation.value = condition.present
    ? "?"
    : normalizeOperator(condition.operator);
  dismissed.value = true;
  await nextTick();
  focusQuick()?.select();
}

function resetQuick() {
  quickEdit.value = undefined;
  quickField.value = undefined;
  quickFocused.value = false;
  quickError.value = "";
  quickValue.value = "";
  relation.value = ":";
  fieldButton = undefined;
}

function closeQuick() {
  const button = fieldButton;
  resetQuick();
  button?.focus();
}

function appendCondition(expression: string, condition: string) {
  const previous = expression.trim();
  if (!previous) return condition;
  // An added AND must constrain every branch of the preceding expression.
  let depth = 0;
  for (const [token] of previous.matchAll(expressionTokens)) {
    if (token === "(" || token === "（") depth++;
    if (token === ")" || token === "）") depth--;
    if (depth === 0 && /^(或|or)$/iu.test(token)) {
      return "(" + previous + ") 且 " + condition;
    }
  }
  return previous + " 且 " + condition;
}

function normalizeOperator(op: string) {
  return ["=", "："].includes(op) ? ":" : op;
}

function commitQuick(value = quickValue.value) {
  const field = quickField.value;
  if (!field || (!present.value && !value.trim())) return;
  const operator = present.value ? ":" : relation.value;
  const checked = present.value
    ? { text: "?" }
    : filterValue(field.alias, value);
  if ("error" in checked) {
    quickError.value = checked.error;
    return;
  }
  const operand = present.value ? "?" : quoteValue(checked.text);
  if (quickEdit.value) {
    const { expression, condition } = quickEdit.value;
    if (model.value !== expression) return closeQuick();
    const changed = operator !== normalizeOperator(condition.operator);
    if (
      changed ||
      present.value !== condition.present ||
      value !== condition.value
    ) {
      const prefix = changed
        ? expression.slice(0, condition.operatorStart) +
          operator +
          expression.slice(
            condition.operatorStart + condition.operator.length,
            condition.valueStart,
          )
        : expression.slice(0, condition.valueStart);
      model.value =
        prefix +
        operand +
        spaceBeforeFollowingToken(operand, expression[condition.end] ?? "") +
        expression.slice(condition.end);
    }
  } else {
    model.value = appendCondition(
      model.value,
      field.label + operator + operand,
    );
    preferText.value = false;
  }
  closeQuick();
}

function moveCondition(from: number, to: number) {
  const conditions =
    parts.value?.filter((part) => part.kind === "condition") ?? [];
  if (quickEdit.value || !conditions[from] || !conditions[to]) return;
  model.value = moveFilterCondition(model.value, conditions, from, to);
}

async function focusExpression() {
  preferText.value = true;
  await nextTick();
  input.value?.focus();
}

async function switchMode(text: boolean) {
  if (quickHasValue.value) return;
  resetQuick();
  if (text) return focusExpression();
  preferText.value = false;
  await nextTick();
  if (parts.value?.length) tokensView.value?.focus();
  else firstField.value?.focus();
}

async function choose(value: string) {
  if (quickFocused.value) {
    commitQuick(value);
    return;
  }
  const current = context.value;
  const el = input.value;
  if (!current || !el) return;

  const tail = model.value.slice(current.end);
  const space = tail && !/^[\s)）]/u.test(tail) ? " " : "";
  const head = model.value.slice(0, current.start) + quoteValue(value) + space;
  model.value = head + tail;
  dismissed.value = true;
  caret.value = head.length;
  await nextTick();
  el.setSelectionRange(head.length, head.length);
}

async function keys(event: KeyboardEvent) {
  if (event.isComposing || composing.value || event.keyCode === 229) return;
  if (
    event.key === "Escape" &&
    (suggestions.value.length || suggestionStatus.value || quickFocused.value)
  ) {
    event.preventDefault();
    event.stopPropagation();
    if (suggestions.value.length || suggestionStatus.value)
      dismissed.value = true;
    else closeQuick();
  } else if (
    event.key === "Enter" &&
    !quickFocused.value &&
    (event.ctrlKey || event.metaKey)
  ) {
    event.preventDefault();
    input.value?.form?.requestSubmit();
  } else if (
    event.key === "Enter" &&
    (highlighted.value >= 0 || quickFocused.value)
  ) {
    const value = suggestions.value[highlighted.value];
    event.preventDefault();
    if (value) await choose(value);
    else if (quickFocused.value) commitQuick();
  } else if (
    suggestions.value.length &&
    (event.key === "ArrowDown" || event.key === "ArrowUp")
  ) {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey)
      return;
    event.preventDefault();
    const last = suggestions.value.length - 1;
    highlighted.value =
      event.key === "ArrowDown"
        ? highlighted.value < last
          ? highlighted.value + 1
          : 0
        : highlighted.value > 0
          ? highlighted.value - 1
          : last;
    await nextTick();
    document
      .getElementById(optionId(highlighted.value))
      ?.scrollIntoView({ block: "nearest" });
  }
}

defineExpose({
  focus: () => {
    if (quickField.value) focusQuick();
    else if (textMode.value) input.value?.focus();
    else firstField.value?.focus();
  },
  focusExpression,
  resetQuick: () => {
    resetQuick();
    tokensView.value?.resetSelection();
  },
});
</script>

<template>
  <div class="filter-input">
    <div class="expression-heading">
      <div class="expression-title">
        <label v-if="textMode" :id="id + '-label'" :for="id">筛选表达式</label>
        <span v-else :id="id + '-label'">筛选条件</span>
        <span v-if="!textMode && conditionCount" class="condition-count">{{
          conditionCount
        }}</span>
        <span
          v-if="model !== applied || quickHasValue"
          class="draft-state"
          role="status"
          >未应用</span
        >
      </div>
      <div role="group" aria-label="编辑方式" class="edit-modes">
        <button
          type="button"
          :aria-pressed="!textMode"
          :disabled="!parts || quickHasValue"
          @click="switchMode(false)"
        >
          <AppIcon name="grid" />胶囊编辑
        </button>
        <button
          type="button"
          :aria-pressed="textMode"
          :disabled="quickHasValue"
          @click="switchMode(true)"
        >
          <AppIcon name="code" />文本编辑
        </button>
      </div>
    </div>
    <div class="field-picker" role="group" aria-label="添加筛选条件">
      <div
        v-for="(group, section) in fieldGroups"
        :key="group.label"
        class="picker-group"
      >
        <div class="group-label">
          <AppIcon :name="group.icon" />{{ group.label }}
        </div>
        <div class="field-buttons">
          <button
            v-for="(field, index) in group.fields"
            :key="field.alias"
            :ref="
              (el) => {
                if (!section && !index) firstField = el as HTMLButtonElement;
              }
            "
            type="button"
            class="field-button"
            :aria-pressed="quickField === field"
            @click="openQuick(field, $event)"
          >
            {{ field.label }}
          </button>
        </div>
      </div>
    </div>
    <div
      class="expression-surface"
      :class="{ 'text-mode': textMode }"
      role="group"
      aria-label="筛选表达式"
      :aria-describedby="describedBy"
    >
      <LibraryFilterTokens
        v-if="!textMode && parts?.length"
        ref="tokensView"
        v-model="model"
        :parts="parts"
        :editing="quickEdit?.condition.index"
        @edit="editCondition"
        @move="moveCondition"
        @empty="firstField?.focus()"
        @discard-edit="resetQuick"
      />
      <p v-else-if="!textMode && !quickField" class="empty-expression">
        <AppIcon name="plus" />点击上方字段添加条件
      </p>
      <div v-if="quickField" class="quick-condition">
        <div class="condition-pill">
          <span class="condition-key" :id="id + '-key'">{{
            quickField.label
          }}</span>
          <AppSelect
            :id="id + '-relation'"
            v-model="relation"
            class="condition-relation"
            :label="quickField.label + '匹配方式'"
            :options="comparisonOptions(quickField.alias)"
          />
          <LibraryFilterDate
            v-if="quickDate"
            :id="id + '-quick'"
            :key="quickEdit?.condition.start ?? 'new-date'"
            ref="dateInput"
            v-model="quickValue"
            :error-id="quickError ? id + '-value-error' : undefined"
            @confirm="commitQuick()"
            @cancel="closeQuick"
          />
          <input
            v-else-if="!present"
            :id="id + '-quick'"
            :aria-labelledby="id + '-key'"
            ref="quickInput"
            v-model="quickValue"
            :role="quickField.suggest ? 'combobox' : undefined"
            :aria-autocomplete="quickField.suggest ? 'list' : undefined"
            :aria-expanded="
              quickField.suggest
                ? quickFocused && !!suggestions.length
                : undefined
            "
            :aria-controls="
              quickFocused && suggestions.length ? listId : undefined
            "
            :aria-activedescendant="
              quickFocused && suggestions[highlighted]
                ? optionId(highlighted)
                : undefined
            "
            :placeholder="
              quickField.alias === 'plot'
                ? '输入简介关键词'
                : quickField.alias === 'rating'
                  ? '输入评分'
                  : quickField.alias === 'runtime'
                    ? '分钟'
                    : '输入' + quickField.label
            "
            :inputmode="
              quickField.alias === 'year'
                ? 'numeric'
                : ['rating', 'runtime'].includes(quickField.alias)
                  ? 'decimal'
                  : undefined
            "
            :aria-invalid="!!quickError"
            :aria-describedby="quickError ? id + '-value-error' : undefined"
            autocomplete="off"
            spellcheck="false"
            @focus="
              quickFocused = true;
              dismissed = !!quickEdit;
            "
            @blur="
              quickFocused = false;
              composing = false;
            "
            @input="dismissed = false"
            @compositionstart="composing = true"
            @compositionend="
              composing = false;
              dismissed = false;
            "
            @keydown="keys"
          />
          <button
            type="button"
            :disabled="!quickHasValue"
            @click="commitQuick()"
          >
            {{ quickEdit ? "确认" : "加入" }}
          </button>
        </div>
        <button
          type="button"
          class="icon-button"
          :aria-label="quickEdit ? '取消编辑条件' : '取消添加条件'"
          @click="closeQuick"
        >
          <AppIcon name="close" />
        </button>
        <LibraryFilterSuggestions
          v-if="quickFocused && suggestions.length"
          :id="listId"
          :field="quickField.label"
          :values="suggestions"
          :highlighted="highlighted"
          @choose="choose"
        />
      </div>
      <p
        v-if="quickError"
        :id="id + '-value-error'"
        class="text-danger"
        role="alert"
      >
        {{ quickError }}
      </p>
      <span
        v-else-if="quickFocused && suggestionStatus"
        class="suggestion-status"
        role="status"
      >
        {{ suggestionStatus }}
      </span>
      <div v-if="textMode" class="expression-input">
        <textarea
          :id="id"
          ref="input"
          v-model="model"
          rows="3"
          placeholder="例如：年份>=2020 且 (类型:剧情 或 类型:纪录片)"
          aria-keyshortcuts="Control+Enter Meta+Enter"
          spellcheck="false"
          autocapitalize="none"
          :aria-invalid="invalid"
          :aria-describedby="describedBy"
          aria-autocomplete="list"
          aria-haspopup="listbox"
          :aria-controls="
            !quickFocused && suggestions.length ? listId : undefined
          "
          :aria-activedescendant="
            !quickFocused && suggestions[highlighted]
              ? optionId(highlighted)
              : undefined
          "
          @focus="syncCaret"
          @blur="
            caret = null;
            composing = false;
          "
          @input="edit"
          @click="syncCaret"
          @select="syncCaret"
          @keyup="syncCaret"
          @compositionstart="composing = true"
          @compositionend="
            composing = false;
            edit();
          "
          @keydown="keys"
        />
        <div class="text-info">
          <span role="status">{{
            (!quickFocused && suggestionStatus) ||
            (parts ? "Ctrl + Enter 应用筛选" : "补全表达式后可切换至胶囊编辑")
          }}</span>
          <span :class="{ 'text-danger': charCount > 512 }"
            >{{ charCount }} / 512</span
          >
        </div>
        <LibraryFilterSuggestions
          v-if="!quickFocused && context && suggestions.length"
          :id="listId"
          :field="context.field"
          :values="suggestions"
          :highlighted="highlighted"
          @choose="choose"
        />
      </div>
    </div>
  </div>
</template>

<style src="./libraryFilterColors.css"></style>
<style scoped>
.filter-input {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: var(--space-5);
}
.expression-heading,
.expression-title,
.edit-modes,
.group-label,
.field-buttons,
.text-info,
.empty-expression {
  display: flex;
  align-items: center;
  gap: var(--space-3);
}
.expression-heading,
.text-info {
  justify-content: space-between;
}
.expression-heading,
.expression-title {
  flex-wrap: wrap;
}
.expression-title {
  font-size: var(--text-md);
  font-weight: var(--weight-semibold);
}
.condition-count,
.draft-state,
.group-label,
.suggestion-status,
.text-info {
  color: var(--muted);
  font-size: var(--text-xs);
  font-weight: var(--weight-medium);
}
.condition-count {
  padding-inline: 6px;
  background: var(--canvas);
  border-radius: 5px;
}
.draft-state {
  color: var(--foreground-link);
}
.edit-modes {
  gap: var(--space-1);
  padding: var(--space-1);
  background: var(--subtle);
  border: 1px solid var(--border);
  border-radius: var(--radius-action);
}
.edit-modes button {
  color: var(--muted);
  background: transparent;
  border-color: transparent;
  min-height: max(32px, calc(var(--control-h) - 4px));
  padding-inline: var(--space-4);
}
.edit-modes button[aria-pressed="true"] {
  color: var(--foreground-link);
  background: var(--surface);
  border-color: var(--selected-border);
  font-weight: var(--weight-semibold);
}
.edit-modes button:disabled:not([aria-pressed="true"]) {
  opacity: 0.65;
}
.filter-input .app-icon {
  width: var(--icon-sm);
  height: var(--icon-sm);
}
.field-picker {
  display: flex;
  gap: var(--space-6);
}
.picker-group {
  flex: 1;
  display: grid;
  align-content: start;
  gap: var(--space-3);
}
.picker-group + .picker-group {
  border-inline-start: 1px solid var(--hairline);
  padding-inline-start: var(--space-6);
}
.group-label {
  font-weight: var(--weight-semibold);
}
.field-buttons {
  flex-wrap: wrap;
}
.field-button {
  flex: 1 0 auto;
  background: var(--subtle);
  border-color: var(--border);
  padding-inline: var(--space-3);
  white-space: nowrap;
}
.field-button[aria-pressed="true"],
.field-button:hover:enabled {
  background: var(--selected);
  color: var(--foreground-link);
  border-color: var(--selected-border);
}
.field-button[aria-pressed="true"] {
  border-color: var(--primary);
}
.expression-surface {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  align-content: start;
  gap: var(--space-3);
  padding: var(--space-4);
  border-radius: var(--radius-action);
  background: var(--subtle);
  border: 1px solid var(--hairline);
}
.expression-surface:has(.empty-expression) {
  border-style: dashed;
  border-color: var(--border);
}
.empty-expression {
  color: var(--muted);
  margin: 0;
}
.expression-surface.text-mode {
  border: 0;
  padding: 0;
  background: transparent;
}
@container filter (min-width: 760px) {
  .expression-surface:has(.expression-parts) {
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
  }
  .quick-condition,
  .suggestion-status,
  .text-danger {
    grid-column: 1 / -1;
  }
}
.expression-input,
.quick-condition {
  position: relative;
  min-width: 0;
}
.filter-input textarea {
  display: block;
  width: 100%;
  font-family: var(--font-mono), var(--font-ui);
}
.text-info {
  margin-top: var(--space-2);
}
.quick-condition,
.condition-pill {
  display: flex;
  align-items: center;
  gap: var(--space-3);
}
.quick-condition {
  width: min(100%, 51rem);
}
.condition-pill {
  flex: 1;
  min-width: 0;
}
.condition-key {
  font-weight: var(--weight-semibold);
  white-space: nowrap;
  padding-inline: var(--space-2);
}
.condition-relation {
  min-width: 8rem;
}
.condition-pill > input {
  flex: 1;
  min-width: 0;
}
.condition-pill > button:not(.condition-relation) {
  color: var(--foreground-link);
  background: var(--selected);
  border-color: var(--selected-border);
  min-width: 5rem;
  margin-inline-start: auto;
}
.condition-pill > button:disabled {
  color: var(--disabled-text);
  background: var(--disabled-bg);
  border-color: var(--border);
}
@container filter (max-width: 990px) {
  .field-picker {
    gap: var(--space-4);
  }
  .picker-group + .picker-group {
    padding-inline-start: var(--space-4);
  }
  .field-buttons {
    gap: var(--space-2);
  }
}
@container filter (max-width: 890px) {
  .field-picker {
    flex-direction: column;
    gap: var(--space-3);
  }
  .picker-group {
    grid-template-columns: 7rem 1fr;
    align-items: center;
  }
  .field-buttons {
    gap: var(--space-3);
  }
  .picker-group + .picker-group {
    border: 0;
    padding: 0;
  }
  .field-button {
    flex: 1;
  }
}
@container filter (max-width: 670px) {
  .quick-condition {
    align-items: start;
  }
  .condition-pill {
    display: grid;
    grid-template-columns: auto 1fr auto;
    align-items: center;
  }
  .condition-pill > input,
  .condition-pill > .date-filter {
    grid-column: 1 / -1;
    grid-row: 2;
    width: 100%;
  }
  .condition-relation {
    justify-self: start;
    min-width: 0;
    padding-inline: var(--space-3);
  }
  .condition-pill > button:not(.condition-relation) {
    min-width: 0;
    padding-inline: var(--space-3);
  }
}
@container filter (max-width: 480px) {
  .filter-input {
    gap: var(--space-4);
  }
  .picker-group {
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-2);
  }
  .field-buttons {
    gap: var(--space-2);
  }
  .field-button {
    padding-inline: var(--space-2);
  }
  .edit-modes button {
    padding-inline: var(--space-3);
    gap: var(--space-2);
  }
  .expression-title {
    font-size: var(--text-sm);
    gap: var(--space-2);
  }
  .expression-surface {
    padding: var(--space-3);
  }
}
@container filter (max-width: 365px) {
  .edit-modes .app-icon {
    display: none;
  }
  .quick-condition,
  .condition-pill {
    gap: var(--space-2);
  }
}
</style>
