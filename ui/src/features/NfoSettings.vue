<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { request, type NfoRule } from "../api";
import { usePreferences } from "../preferences";
import { newIntentKey } from "../intent";
import { navigate } from "../navigation";
import NfoValue from "./NfoValue.vue";
import AppSelect from "../components/AppSelect.vue";
import AppIcon from "../components/AppIcon.vue";
const rules = defineModel<NfoRule[]>({ default: () => [] });
defineProps<{ dirty: boolean }>();
const prefs = usePreferences();
const q = ref(""),
  sample = ref(""),
  error = ref(""),
  busy = ref(false);
const editing = ref("");
watch(q, () => (editing.value = ""));
const filtered = computed(() =>
  rules.value.filter(
    (r) =>
      r.id === editing.value ||
      [r.source, r.target].some((v) =>
        v.toLowerCase().includes(q.value.trim().toLowerCase()),
      ),
  ),
);
const scopes = [
  { value: "both", label: "类别和标签" },
  { value: "genre", label: "仅类别" },
  { value: "tag", label: "仅标签" },
] as const;
const actions = [
  { value: "replace", label: "替换为" },
  { value: "remove", label: "移除" },
] as const;
function add() {
  q.value = "";
  rules.value.unshift({
    id: newIntentKey(),
    source: "",
    action: "replace",
    target: "",
    enabled: true,
    scope: "both",
  });
}
type Trace = { path: string[]; result: string | null };
const trace = ref<Record<"genre" | "tag", Trace>>();
watch(
  [sample, rules],
  () => {
    trace.value = undefined;
    error.value = "";
  },
  { deep: true },
);
async function test() {
  busy.value = true;
  error.value = "";
  const body = JSON.stringify({ source: sample.value, rules: rules.value });
  try {
    const data = await request<Record<"genre" | "tag", Trace>>(
      "/nfo-mappings/test",
      { method: "POST", body },
    );
    if (body === JSON.stringify({ source: sample.value, rules: rules.value }))
      trace.value = data;
  } catch (e) {
    error.value = (e as Error).message;
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <section class="rules">
    <p class="muted">
      仅在生成 NFO 时替换或移除整项名称，忽略大小写。优先使用字段专用规则。
    </p>
    <div class="row">
      <input
        type="search"
        v-model="q"
        placeholder="搜索原始或目标名称"
        aria-label="搜索映射"
      />
      <button type="button" @click="add" class="primary">添加映射</button>
      <button
        type="button"
        :disabled="dirty || !rules.some((r) => r.enabled)"
        @click="navigate('/library?map=1')"
      >
        应用到媒体库
      </button>
    </div>
    <p v-if="dirty" class="muted small">保存设置后即可应用到媒体库。</p>
    <div v-if="filtered.length" class="table">
      <div class="line head muted small">
        <span>启用</span><span>原始名称</span><span>操作</span
        ><span>目标名称</span><span>应用范围</span>
      </div>
      <div
        v-for="r in filtered"
        :key="r.id"
        class="line"
        @focusin="editing = r.id"
      >
        <label class="checkbox-label enabled"
          ><input
            type="checkbox"
            v-model="r.enabled"
            :aria-label="'启用映射 ' + r.source"
          /><span>启用</span></label
        >
        <NfoValue
          v-model="r.source"
          :field="r.scope"
          required
          aria-label="原始名称"
          placeholder="原始名称"
        />
        <AppSelect
          v-model="r.action"
          :options="actions"
          label="映射操作"
          @update:model-value="
            (v) => {
              if (v === 'remove') r.target = '';
            }
          "
        />
        <NfoValue
          v-if="r.action === 'replace'"
          v-model="r.target"
          :field="r.scope"
          required
          aria-label="目标名称"
          placeholder="目标名称"
        />
        <span v-else class="text-danger">移除此项</span>
        <AppSelect
          class="scope"
          v-model="r.scope"
          :options="scopes"
          label="应用范围"
        />
        <button
          type="button"
          class="quiet"
          :aria-label="'删除映射 ' + r.source"
          title="删除映射"
          @click="rules.splice(rules.indexOf(r), 1)"
        >
          <AppIcon name="close" />
        </button>
      </div>
    </div>
    <p v-else class="empty-note">
      {{
        rules.length
          ? "没有匹配的映射"
          : "暂无映射。添加第一条规则，例如 apple → 苹果。"
      }}
    </p>
  </section>
  <section class="test">
    <h3 class="settings-group-title">测试映射</h3>
    <div class="row">
      <NfoValue
        v-model="sample"
        field="both"
        placeholder="输入要测试的名称"
        aria-label="测试名称"
        @keydown.enter.prevent="sample.trim() && !busy && test()"
      />
      <button type="button" :disabled="!sample.trim() || busy" @click="test">
        {{ busy ? "测试中…" : "测试规则" }}
      </button>
    </div>
    <p v-if="error" role="alert" class="feedback error">{{ error }}</p>
    <div v-if="trace" aria-live="polite">
      <p v-for="(t, k) in trace" :key="k">
        <strong>{{ k === "tag" ? "标签" : "类别" }}</strong
        >　{{ t.path.join(" → ")
        }}{{
          t.result === null
            ? " → 移除"
            : t.path.length === 1
              ? "（保持原值）"
              : ""
        }}
      </p>
    </div>
  </section>
  <section class="test">
    <h3 class="settings-group-title">编辑偏好</h3>
    <label class="checkbox-label enabled"
      ><input type="checkbox" v-model="prefs.syncNfo" />编辑影片时默认同步到分盘
      NFO</label
    >
    <div class="row">
      <small class="muted">仅保存在当前客户端</small
      ><button
        type="button"
        class="text-action"
        :disabled="!prefs.syncNfo"
        @click="prefs.syncNfo = false"
      >
        恢复默认
      </button>
    </div>
  </section>
</template>
<style scoped>
.rules,
.test {
  display: grid;
  min-width: 0;
  gap: 14px;
  container-type: inline-size;
  overflow-wrap: anywhere;
}
.test {
  border-top: 1px solid var(--border);
  padding-top: 18px;
}
.row,
.enabled {
  display: flex;
  gap: 10px;
  align-items: center;
  flex-wrap: wrap;
}
.line :is(input:not([type="checkbox"]), .app-select) {
  width: 100%;
}
.enabled {
  flex-wrap: nowrap;
}
.row input {
  flex: 1 1 170px;
  min-width: 0;
}
.line {
  display: grid;
  align-items: center;
  gap: 8px;
  grid-template-columns: 36px minmax(0, 1fr) 96px minmax(0, 1fr) 134px 38px;
  border-bottom: 1px solid var(--border);
  padding: 10px 0;
}
.line > * {
  min-width: 0;
}
.line .enabled {
  justify-content: center;
}
.line .enabled span {
  display: none;
}
.line button.quiet {
  padding: 6px;
}
.line svg {
  width: 16px;
  height: 16px;
}
@container (max-width:630px) {
  .head {
    display: none;
  }
  .line:not(.head) {
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    padding: 14px 0;
  }
  .line .enabled {
    justify-content: flex-start;
  }
  .line .enabled span {
    display: inline;
  }
  .line button.quiet {
    grid-row: 1;
    grid-column: 2;
    justify-self: end;
  }
  .line > :nth-child(2) {
    grid-row: 2;
    grid-column: 1/-1;
  }
  .line > .scope {
    grid-column: 1/-1;
  }
}
</style>
