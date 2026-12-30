import { filterFields } from "./libraryFilterFields";

export const reserved = /^(且|或|非|and|or|not|\?)$/iu;
export const separator = /[\s()（）:：=~<>"]/u;
export const expressionTokens =
  /"(?:\\[\s\S]|[^"\\])*(?:(?<closed>")|\\?$)|[<>]=?|[()（）:：=~"]|[^\s()（）:：=~<>"]+/gu;

const fieldsByName = new Map<string, (typeof filterFields)[number]>();
for (const field of filterFields) {
  fieldsByName.set(field.label, field);
  fieldsByName.set(field.alias, field);
  if (field.extraLabel) fieldsByName.set(field.extraLabel, field);
}

export function fieldByName(name: string) {
  return fieldsByName.get(name.toLowerCase());
}

export function quoteValue(value: string) {
  return separator.test(value) || reserved.test(value) || value.includes("\\")
    ? '"' + value.replace(/["\\]/gu, "\\$&") + '"'
    : value;
}

export interface FilterCondition {
  kind: "condition";
  field: (typeof filterFields)[number];
  operator: string;
  value: string;
  present: boolean;
  start: number;
  operatorStart: number;
  valueStart: number;
  end: number;
  index: number;
}

export interface FilterSyntax {
  kind: "syntax";
  type: "open" | "close" | "and" | "or" | "not";
  text: string;
  start: number;
}

export type FilterPart = FilterCondition | FilterSyntax;

export interface FilterGroup {
  kind: "group";
  start: number;
  end: number;
  open: string;
  close: string;
  parts: FilterDisplayPart[];
}

export type FilterDisplayPart = FilterPart | FilterGroup;

export function groupFilterParts(parts: FilterPart[]) {
  const root: FilterDisplayPart[] = [];
  const groups: FilterGroup[] = [];
  for (const part of parts) {
    if (part.kind === "syntax" && part.type === "close") {
      const group = groups.pop()!;
      group.close = part.text;
      group.end = partEnd(part);
      continue;
    }
    const siblings = groups.at(-1)?.parts ?? root;
    if (part.kind === "syntax" && part.type === "open") {
      const group: FilterGroup = {
        kind: "group",
        start: part.start,
        end: part.start,
        open: part.text,
        close: "",
        parts: [],
      };
      groups.push(group);
      siblings.push(group);
    } else {
      siblings.push(part);
    }
  }
  return root;
}

export function spaceBeforeFollowingToken(value: string, following: string) {
  return value &&
    following &&
    !separator.test(following) &&
    !separator.test(value.at(-1) ?? "")
    ? " "
    : "";
}

// Only show capsules when the whole expression can be represented. The engine
// still validates field types, comparisons and limits when applying the draft.
export function parseFilterParts(expression: string): FilterPart[] | undefined {
  const tokens = [...expression.matchAll(expressionTokens)];
  const parts: FilterPart[] = [];
  let needsCondition = true;
  let depth = 0;
  let index = 0;
  for (let i = 0; i < tokens.length; i++) {
    const token = tokens[i];
    const word = token[0];
    if (needsCondition) {
      if (word === "(" || word === "（" || /^(非|not)$/iu.test(word)) {
        const open = word === "(" || word === "（";
        if (open) depth++;
        parts.push({
          kind: "syntax",
          type: open ? "open" : "not",
          text: word,
          start: token.index,
        });
        continue;
      }

      const field = fieldByName(word);
      const operator = tokens[i + 1]?.[0];
      const operand = tokens[i + 2];
      if (
        !field ||
        !operator ||
        !/^([:：=~]|[<>]=?)$/u.test(operator) ||
        !operand
      )
        return;
      const raw = operand[0];
      const quoted = raw.startsWith('"');
      if (quoted && !/^"(?:\\["\\]|[^"\\])*"$/u.test(raw)) return;
      if (
        !quoted &&
        (separator.test(raw[0]) || /^(且|或|非|and|or|not)$/iu.test(raw))
      )
        return;
      parts.push({
        kind: "condition",
        field,
        operator,
        value: quoted ? raw.slice(1, -1).replace(/\\(["\\])/gu, "$1") : raw,
        present: raw === "?",
        start: token.index,
        operatorStart: tokens[i + 1].index,
        valueStart: operand.index,
        end: operand.index + raw.length,
        index: index++,
      });
      i += 2;
      needsCondition = false;
    } else {
      let type: FilterSyntax["type"];
      if ((word === ")" || word === "）") && depth > 0) {
        depth--;
        type = "close";
      } else if (/^(且|或|and|or)$/iu.test(word)) {
        needsCondition = true;
        type = /^(且|and)$/iu.test(word) ? "and" : "or";
      } else {
        return;
      }
      parts.push({ kind: "syntax", type, text: word, start: token.index });
    }
  }
  if (depth || (needsCondition && tokens.length)) return;
  return parts;
}

export function partEnd(part: FilterPart) {
  return part.kind === "condition" ? part.end : part.start + part.text.length;
}

export function replaceFilterSpan(
  expression: string,
  start: number,
  end: number,
  replacement: string,
) {
  return (
    expression.slice(0, start) +
    spaceBeforeFollowingToken(
      expression[start - 1] ?? "",
      replacement[0] ?? "",
    ) +
    replacement +
    spaceBeforeFollowingToken(replacement, expression[end] ?? "") +
    expression.slice(end)
  );
}

export function selectedFilterSpan(parts: FilterPart[], selected: number[]) {
  if (!selected.length) return;
  const first = Math.min(...selected);
  const last = Math.max(...selected);
  if (last - first + 1 !== selected.length) return;

  let start = parts.findIndex(
    (part) => part.kind === "condition" && part.index === first,
  );
  let end = parts.findIndex(
    (part) => part.kind === "condition" && part.index === last,
  );
  if (start < 0 || end < 0) return;

  let conditions = 0;
  let exactGroup: { open: number; close: number } | undefined;
  const groups: { part: number; first: number }[] = [];
  for (const [i, part] of parts.entries()) {
    if (part.kind === "condition") {
      conditions++;
    } else if (part.type === "open") {
      groups.push({ part: i, first: conditions });
    } else if (part.type === "close") {
      const group = groups.pop()!;
      const groupLast = conditions - 1;
      if (group.first > last || groupLast < first) continue;

      if (first <= group.first && groupLast <= last) {
        start = Math.min(start, group.part);
        end = Math.max(end, i);
        if (group.first === first && groupLast === last) {
          exactGroup = { open: partEnd(parts[group.part]), close: part.start };
        }
      } else if (group.first > first || groupLast < last) {
        // A selection can be inside a group or contain it in full.
        return;
      }
    }
  }

  const operandStart = start;
  while (start > 0) {
    const prefix = parts[start - 1];
    if (prefix.kind !== "syntax" || prefix.type !== "not") break;
    start--;
  }
  const atom = first === last || !!exactGroup;
  return {
    start: parts[start].start,
    end: partEnd(parts[end]),
    atom,
    negationEnd:
      atom && start < operandStart ? partEnd(parts[start]) : undefined,
    group: exactGroup,
  };
}

export function moveFilterCondition(
  expression: string,
  conditions: { start: number; end: number }[],
  from: number,
  to: number,
) {
  const order = conditions.map(({ start, end }) =>
    expression.slice(start, end),
  );
  const [moved] = order.splice(from, 1);
  order.splice(to, 0, moved);
  let end = 0;
  let result = "";
  for (const [index, slot] of conditions.entries()) {
    const condition = order[index];
    result += expression.slice(end, slot.start) + condition;
    result += spaceBeforeFollowingToken(condition, expression[slot.end] ?? "");
    end = slot.end;
  }
  return result + expression.slice(end);
}

export function siblingOperands(
  parts: FilterDisplayPart[],
  start: number,
): { key: number; start: number; end: number }[] {
  if (parts.some((part) => part.kind !== "syntax" && part.start === start)) {
    const operands = [];
    let prefix: number | undefined;
    for (const part of parts) {
      if (part.kind === "syntax") {
        if (part.type === "not") prefix ??= part.start;
      } else {
        operands.push({
          key: part.start,
          start: prefix ?? part.start,
          end: part.end,
        });
        prefix = undefined;
      }
    }
    return operands;
  }
  for (const part of parts) {
    if (part.kind !== "group") continue;
    const siblings = siblingOperands(part.parts, start);
    if (siblings.length) return siblings;
  }
  return [];
}

export function removeFilterOperand(
  expression: string,
  parts: FilterPart[],
  operand: { start: number; end: number },
) {
  let start = parts.findIndex((part) => part.start === operand.start);
  let end = parts.findIndex((part) => partEnd(part) === operand.end);
  if (start < 0 || end < start) return expression;

  for (;;) {
    let previous = parts[start - 1];
    while (previous?.kind === "syntax" && previous.type === "not") {
      start--;
      previous = parts[start - 1];
    }
    const next = parts[end + 1];
    if (
      previous?.kind === "syntax" &&
      previous.type === "open" &&
      next?.kind === "syntax" &&
      next.type === "close"
    ) {
      // A group with no other operands disappears with the selected condition.
      start--;
      end++;
      continue;
    }
    // AND binds more tightly, so remove it before an adjacent OR.
    if (previous?.kind === "syntax" && previous.type === "and") start--;
    else if (next?.kind === "syntax" && next.type === "and") end++;
    else if (previous?.kind === "syntax" && previous.type === "or") start--;
    else if (next?.kind === "syntax" && next.type === "or") end++;
    break;
  }

  const head = expression.slice(0, parts[start].start).trimEnd();
  const tail = expression.slice(partEnd(parts[end])).trimStart();
  const space =
    head && tail && !/[（(]$/u.test(head) && !/^[）)]/u.test(tail) ? " " : "";
  return head + space + tail;
}
