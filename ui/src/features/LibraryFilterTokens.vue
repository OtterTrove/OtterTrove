<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import AppIcon from "../components/AppIcon.vue";
import LibraryFilterGroup from "./LibraryFilterGroup.vue";
import {
  groupFilterParts,
  partEnd,
  moveFilterCondition,
  removeFilterOperand,
  replaceFilterSpan,
  selectedFilterSpan,
  siblingOperands,
  type FilterCondition,
  type FilterGroup,
  type FilterPart,
  type FilterSyntax,
} from "./libraryFilterExpression";

const props = defineProps<{
  parts: FilterPart[];
  editing?: number;
}>();
const emit = defineEmits<{
  edit: [condition: FilterCondition, button: HTMLButtonElement];
  move: [from: number, to: number];
  empty: [];
  discardEdit: [];
}>();
const expression = defineModel<string>({ required: true });
const comparisonLabels: Record<string, string> = {
  "~": "包含",
  ">=": "≥",
  "<=": "≤",
};
const row = ref<HTMLElement>();
const conditions = computed(() =>
  props.parts.filter((part) => part.kind === "condition"),
);
const displayParts = computed(() => groupFilterParts(props.parts));
const selecting = ref(false);
const selected = ref<number[]>([]);
const span = computed(() => selectedFilterSpan(props.parts, selected.value));
const canGroup = computed(() => {
  if (!span.value) return false;
  if (span.value.group) return span.value.negationEnd === undefined;
  return selected.value.length > 1;
});
const movable = computed(
  () =>
    conditions.value.length > 1 &&
    props.editing === undefined &&
    !selecting.value,
);
const dragging = ref<number>();
const target = ref<number>();
const draggingGroup = ref<number>();
const groupTarget = ref<number>();
let groupPress:
  | {
      group: FilterGroup;
      id: number;
      x: number;
      y: number;
      capture: HTMLElement;
    }
  | undefined;
const announcement = ref("");
let press: { index: number; id: number; x: number; y: number } | undefined;
let suppressClick = false;

function cancelDrag() {
  press = undefined;
  groupPress = undefined;
  dragging.value = undefined;
  target.value = undefined;
  draggingGroup.value = undefined;
  groupTarget.value = undefined;
}
watch(() => props.parts, cancelDrag);

function resetSelection() {
  selecting.value = false;
  selected.value = [];
}

function toggleSelection() {
  if (selecting.value) resetSelection();
  else selecting.value = true;
}

function toggleOperator(part: FilterSyntax) {
  const chinese = part.text === "且" || part.text === "或";
  const replacement =
    part.type === "and" ? (chinese ? "或" : "OR") : chinese ? "且" : "AND";
  expression.value = replaceFilterSpan(
    expression.value,
    part.start,
    partEnd(part),
    replacement,
  );
}

function conditionLabel(condition: FilterCondition) {
  return (
    condition.field.label +
    " " +
    condition.operator +
    " " +
    (condition.present ? "有值" : condition.value)
  );
}

async function remove(condition: FilterCondition) {
  const index = condition.index;
  if (props.editing !== undefined && props.editing !== index) return;
  if (props.editing === index) emit("discardEdit");
  const remaining = conditions.value.length - 1;
  expression.value = removeFilterOperand(
    expression.value,
    props.parts,
    condition,
  );
  selected.value = selected.value
    .filter((item) => item !== index)
    .map((item) => (item > index ? item - 1 : item));
  announcement.value = "已删除条件 " + conditionLabel(condition);
  if (remaining === 0) {
    emit("empty");
    return;
  }
  await nextTick();
  focus(Math.min(index, remaining - 1));
}

function groupMembers(group: FilterGroup) {
  return conditions.value.filter(
    (part) => part.start > group.start && part.end < group.end,
  );
}

function selectGroup(group: FilterGroup, event: MouseEvent) {
  if (props.editing !== undefined || (suppressClick && event.detail !== 0)) {
    suppressClick = false;
    return;
  }
  const members = groupMembers(group).map((part) => part.index);
  if (
    selecting.value &&
    members.length === selected.value.length &&
    members.every((index) => selected.value.includes(index))
  ) {
    resetSelection();
    return;
  }
  selecting.value = true;
  selected.value = members;
}

async function removeGroup(group: FilterGroup) {
  if (props.editing !== undefined) return;
  const members = groupMembers(group);
  const remaining = conditions.value.length - members.length;
  expression.value = removeFilterOperand(expression.value, props.parts, group);
  resetSelection();
  if (!remaining) return emit("empty");
  announcement.value = "已删除括号分组";
  await nextTick();
  focus(Math.min(members[0].index, remaining - 1));
}

function startGroupDrag(group: FilterGroup, event: PointerEvent) {
  suppressClick = false;
  if (props.editing !== undefined || !event.isPrimary || event.button !== 0)
    return;
  if (siblingOperands(displayParts.value, group.start).length < 2) return;
  groupPress = {
    group,
    id: event.pointerId,
    x: event.clientX,
    y: event.clientY,
    capture: event.currentTarget as HTMLElement,
  };
}

function trackGroupDrag(
  event: PointerEvent,
  gesture: NonNullable<typeof groupPress>,
) {
  if (gesture.id !== event.pointerId) return;
  if (draggingGroup.value === undefined) {
    if (Math.hypot(event.clientX - gesture.x, event.clientY - gesture.y) < 7)
      return;
    gesture.capture.setPointerCapture(event.pointerId);
    draggingGroup.value = gesture.group.start;
    suppressClick = true;
  }
  const siblings = siblingOperands(displayParts.value, gesture.group.start);
  let element = document
    .elementFromPoint(event.clientX, event.clientY)
    ?.closest<HTMLElement>("[data-operand-start]");
  groupTarget.value = undefined;
  while (element && row.value?.contains(element)) {
    const key = Number(element.dataset.operandStart);
    if (key === gesture.group.start) break;
    if (siblings.some((operand) => operand.key === key)) {
      groupTarget.value = key;
      break;
    }
    element = element.parentElement?.closest<HTMLElement>(
      "[data-operand-start]",
    );
  }
}

async function moveGroup(group: FilterGroup, targetKey: number) {
  const siblings = siblingOperands(displayParts.value, group.start);
  const from = siblings.findIndex((operand) => operand.key === group.start);
  const to = siblings.findIndex((operand) => operand.key === targetKey);
  if (from < 0 || to < 0 || from === to) return;
  const members = groupMembers(group);
  const boundary = from < to ? siblings[to].end : siblings[to].start;
  const first =
    conditions.value.filter((part) => part.end <= boundary).length -
    (from < to ? members.length : 0);
  expression.value = moveFilterCondition(expression.value, siblings, from, to);
  selecting.value = true;
  selected.value = members.map((_, offset) => first + offset);
  announcement.value = "已移动括号分组";
  await nextTick();
  focus(first);
}

function groupKeys(group: FilterGroup, event: KeyboardEvent) {
  if (!event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  const siblings = siblingOperands(displayParts.value, group.start);
  const index = siblings.findIndex((operand) => operand.key === group.start);
  const next = siblings[index + (event.key === "ArrowLeft" ? -1 : 1)];
  if (!next) return;
  event.preventDefault();
  void moveGroup(group, next.key);
}

const groupControls = computed(() => ({
  disabled: props.editing !== undefined,
  selected: (group: FilterGroup) =>
    selecting.value &&
    groupMembers(group).every((part) => selected.value.includes(part.index)),
  drop: (group: FilterGroup) => groupTarget.value === group.start,
  dragging: (group: FilterGroup) => draggingGroup.value === group.start,
  select: selectGroup,
  press: startGroupDrag,
  remove: removeGroup,
  keys: groupKeys,
}));

function groupSelection() {
  const range = span.value;
  if (!range || !canGroup.value) return;
  const replacement = range.group
    ? expression.value.slice(range.group.open, range.group.close).trim()
    : "(" + expression.value.slice(range.start, range.end) + ")";
  expression.value = replaceFilterSpan(
    expression.value,
    range.start,
    range.end,
    replacement,
  );
}

function negateSelection() {
  const range = span.value;
  if (!range) return;
  const operand = expression.value.slice(range.start, range.end);
  const replacement =
    range.negationEnd !== undefined
      ? expression.value.slice(range.negationEnd, range.end).trimStart()
      : "非 " + (range.atom ? operand : "(" + operand + ")");
  expression.value = replaceFilterSpan(
    expression.value,
    range.start,
    range.end,
    replacement,
  );
}

function startDrag(index: number, event: PointerEvent) {
  suppressClick = false;
  if (!movable.value || !event.isPrimary || event.button !== 0) return;
  press = { index, id: event.pointerId, x: event.clientX, y: event.clientY };
}

function trackDrag(event: PointerEvent) {
  if (groupPress) return trackGroupDrag(event, groupPress);
  if (!press || press.id !== event.pointerId) return;
  if (dragging.value === undefined) {
    if (Math.hypot(event.clientX - press.x, event.clientY - press.y) < 7)
      return;
    const button = row.value?.querySelector<HTMLButtonElement>(
      '[data-condition-index="' + press.index + '"]',
    );
    button?.setPointerCapture(event.pointerId);
    dragging.value = press.index;
    suppressClick = true;
  }
  const over = document
    .elementFromPoint(event.clientX, event.clientY)
    ?.closest<HTMLElement>("[data-drop-index]");
  target.value =
    over && row.value?.contains(over)
      ? Number(over.dataset.dropIndex)
      : undefined;
}

async function move(from: number, to: number) {
  if (from === to || to < 0 || to >= conditions.value.length) return;
  const field = conditions.value[from].field.label;
  emit("move", from, to);
  announcement.value = field + "已移到第 " + (to + 1) + " 个条件";
  await nextTick();
  focus(to);
}

function finishDrag(event: PointerEvent) {
  if (groupPress?.id === event.pointerId) {
    const group = groupPress.group;
    const to = groupTarget.value;
    cancelDrag();
    if (to !== undefined) void moveGroup(group, to);
    return;
  }
  if (press?.id !== event.pointerId) return;
  const from = dragging.value;
  const to = target.value;
  cancelDrag();
  if (from !== undefined && to !== undefined) void move(from, to);
}

function keyboardMove(index: number, event: KeyboardEvent) {
  if (
    !movable.value ||
    !event.altKey ||
    event.ctrlKey ||
    event.metaKey ||
    event.shiftKey
  )
    return;
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  event.preventDefault();
  return move(index, index + (event.key === "ArrowLeft" ? -1 : 1));
}

function activate(condition: FilterCondition, event: MouseEvent) {
  if (suppressClick && event.detail !== 0) {
    suppressClick = false;
    return;
  }
  if (selecting.value) {
    const index = condition.index;
    selected.value = selected.value.includes(index)
      ? selected.value.filter((item) => item !== index)
      : [...selected.value, index];
    return;
  }
  emit("edit", condition, event.currentTarget as HTMLButtonElement);
}

function dropSide(index: number) {
  if (
    dragging.value === undefined ||
    dragging.value === index ||
    target.value !== index
  )
    return;
  return dragging.value < index ? "after" : "before";
}

function focus(index = 0) {
  row.value
    ?.querySelector<HTMLButtonElement>('[data-condition-index="' + index + '"]')
    ?.focus();
}
defineExpose({ focus, resetSelection });
</script>

<template>
  <div
    ref="row"
    class="expression-parts"
    @pointermove="trackDrag"
    @pointerup="finishDrag"
    @pointercancel="cancelDrag"
    @lostpointercapture="cancelDrag"
    @pointerleave="
      dragging === undefined && draggingGroup === undefined && cancelDrag()
    "
    @dragstart.prevent
  >
    <LibraryFilterGroup
      :parts="displayParts"
      :controls="groupControls"
      v-slot="{ part }"
    >
      <template v-if="part.kind === 'syntax'">
        <button
          v-if="part.type === 'and' || part.type === 'or'"
          type="button"
          class="expression-logic"
          :aria-label="'将' + (part.type === 'and' ? '且改为或' : '或改为且')"
          :disabled="editing !== undefined"
          @click="toggleOperator(part)"
        >
          {{ part.text }}
        </button>
        <span v-else class="expression-syntax">{{ part.text }}</span>
      </template>
      <div
        v-else
        class="expression-condition library-filter-color"
        :style="{ '--filter-hue': part.field.hue }"
        :class="{ dragging: dragging === part.index }"
        :data-drop-index="part.index"
        :data-operand-start="part.start"
        :data-drop="
          groupTarget === part.start ? 'before' : dropSide(part.index)
        "
      >
        <button
          type="button"
          class="expression-edit"
          :class="{ movable }"
          :data-condition-index="part.index"
          :aria-label="
            (selecting ? '选择条件 ' : '编辑条件 ') + conditionLabel(part)
          "
          :aria-pressed="
            selecting ? selected.includes(part.index) : editing === part.index
          "
          :aria-keyshortcuts="
            movable ? 'Alt+ArrowLeft Alt+ArrowRight' : undefined
          "
          @pointerdown="startDrag(part.index, $event)"
          @keydown="keyboardMove(part.index, $event)"
          @keydown.delete.prevent="remove(part)"
          @click="activate(part, $event)"
        >
          <span class="expression-key">{{ part.field.label }}</span>
          <span class="expression-value">
            <span
              v-if="!part.present && ![':', '：', '='].includes(part.operator)"
              class="expression-operator"
              >{{ comparisonLabels[part.operator] ?? part.operator }}</span
            >
            {{ part.present ? "有值" : part.value }}
          </span>
        </button>
        <button
          type="button"
          class="expression-remove"
          :aria-label="'删除条件 ' + conditionLabel(part)"
          :disabled="editing !== undefined && editing !== part.index"
          @click="remove(part)"
        >
          <AppIcon name="close" />
        </button>
      </div>
    </LibraryFilterGroup>
    <span class="reorder-announcement" role="status">{{ announcement }}</span>
  </div>
  <div class="selection-tools" role="group" aria-label="编辑表达式结构">
    <button
      type="button"
      class="text-action"
      :aria-pressed="selecting"
      :disabled="editing !== undefined"
      @click="toggleSelection"
    >
      <AppIcon name="check" v-if="selecting" />
      <AppIcon name="list" v-else />
      {{ selecting ? "结束选择" : "选择条件" }}
    </button>
    <template v-if="selecting">
      <button type="button" :disabled="!canGroup" @click="groupSelection">
        {{ span?.group ? "去括号" : "加括号" }}
      </button>
      <button type="button" :disabled="!span" @click="negateSelection">
        {{ span?.negationEnd !== undefined ? "取消取反" : "取反" }}
      </button>
      <span class="muted selection-hint" role="status">
        {{
          !selected.length
            ? "点击胶囊选择条件"
            : !span
              ? "请选择连续的条件，跨组时需选中整组"
              : "已选 " + selected.length + " 个条件"
        }}
      </span>
    </template>
  </div>
</template>

<style scoped>
.expression-parts {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2) var(--space-3);
  min-width: 0;
}
.reorder-announcement {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip-path: inset(50%);
}
.expression-condition {
  position: relative;
  display: inline-flex;
  align-items: stretch;
  max-width: 100%;
  min-width: 0;
  border: 1px solid var(--filter-key-line);
  border-radius: var(--radius-action);
  background: var(--surface);
}
.expression-edit {
  min-width: 0;
  padding: 0;
  gap: 0;
  border: 0;
  border-radius: var(--radius-action) 0 0 var(--radius-action);
  text-align: start;
  user-select: none;
}
.expression-edit.movable {
  cursor: grab;
  touch-action: none;
}
.expression-condition.dragging {
  opacity: 0.5;
}
.expression-edit:active:enabled.movable {
  cursor: grabbing;
}
.expression-condition[data-drop]::after {
  position: absolute;
  content: "";
  inset-block: var(--space-1);
  inset-inline-start: calc(-1 * var(--space-2));
  width: 2px;
  border-radius: 2px;
  background: var(--ring);
}
.expression-condition[data-drop="after"]::after {
  inset-inline-start: auto;
  inset-inline-end: calc(-1 * var(--space-2));
}
.expression-edit[aria-pressed="true"],
.expression-edit:hover:enabled {
  background: var(--filter-key-bg);
  color: var(--filter-key-ink);
}
.expression-condition:has(.expression-edit[aria-pressed="true"]) {
  box-shadow: 0 0 0 1px var(--filter-key-ink);
}
.expression-remove {
  width: var(--control-h);
  flex: none;
  padding: 0;
  border: 0;
  border-radius: 0 var(--radius-action) var(--radius-action) 0;
  color: var(--muted);
}
.expression-remove:hover:enabled {
  background: var(--danger-soft);
  color: var(--danger);
}
.expression-logic {
  padding-inline: var(--space-3);
  border-color: var(--border);
  border-radius: var(--radius-sm);
  background: var(--surface);
  color: var(--foreground-link);
  font-weight: var(--weight-medium);
}
.expression-logic:hover:enabled {
  border-color: var(--selected-border);
}
.selection-tools {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2);
}
.selection-tools:has(.selection-hint) {
  grid-column: 1 / -1;
}
.selection-tools .app-icon {
  width: var(--icon-sm);
  height: var(--icon-sm);
}
.selection-tools button[aria-pressed="true"] {
  background: var(--selected);
}
.selection-hint {
  font-size: var(--text-xs);
}
.expression-key {
  display: grid;
  align-self: stretch;
  place-items: center;
  padding-inline: var(--space-3);
  border-radius: var(--radius-action) 0 0 var(--radius-action);
  background: var(--filter-key-bg);
  color: var(--filter-key-ink);
  white-space: nowrap;
}
.expression-value {
  min-width: 0;
  padding: var(--space-1) var(--space-2) var(--space-1) var(--space-3);
  overflow-wrap: anywhere;
}
.expression-operator,
.expression-syntax {
  color: var(--muted);
}
.expression-syntax {
  white-space: nowrap;
}
</style>
