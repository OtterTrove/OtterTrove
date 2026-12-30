<script setup lang="ts">
import { computed, nextTick, ref, watch, onBeforeUnmount } from "vue";
import type { components } from "../generated/api";
import { request, requestResponse, ApiError } from "../api";
import { useToast } from "../toast";
import SettingsPanelHeader from "../components/SettingsPanelHeader.vue";
import AppIcon from "../components/AppIcon.vue";

type Status = components["schemas"]["Status"];
type Key = components["schemas"]["KeyInfo"];
const props = defineProps<{ active: boolean; desktop: boolean }>();
const emit = defineEmits<{ dirty: [value: boolean]; submit: [] }>();
const toast = useToast();
const path = "/external-access";
const status = ref<Status>(),
  draft = ref<Status["config"]>();
const busy = ref(false),
  failure = ref(""),
  conflict = ref(false),
  keyError = ref("");
const name = ref(""),
  secret = ref(""),
  target = ref<Key>();
const keyDialog = ref<HTMLDialogElement>(),
  confirmDialog = ref<HTMLDialogElement>(),
  revokeDialog = ref<HTMLDialogElement>();
const invalidPort = computed(
  () =>
    !draft.value ||
    !Number.isInteger(draft.value.port) ||
    draft.value.port < 1 ||
    draft.value.port > 65535,
);
const dirty = computed(
  () =>
    !!draft.value &&
    JSON.stringify(draft.value) !== JSON.stringify(status.value?.config),
);
watch(dirty, (value) => emit("dirty", value), { flush: "sync" });
const insecure = computed(
  () =>
    draft.value?.remote &&
    !draft.value.require_key &&
    (draft.value.http || draft.value.mcp),
);
const host =
  props.desktop || !/^\d+\.\d+\.\d+\.\d+$/.test(location.hostname)
    ? "127.0.0.1"
    : location.hostname;
const base = computed(
  () =>
    "http://" +
    (status.value?.config.remote ? host : "127.0.0.1") +
    ":" +
    status.value?.config.port,
);
const endpoints = computed(() =>
  [
    { title: "HTTP API", suffix: "/v1", enabled: status.value?.config.http },
    {
      title: "OpenAPI",
      suffix: "/v1/openapi.json",
      enabled: status.value?.config.http,
    },
    { title: "MCP", suffix: "/mcp", enabled: status.value?.config.mcp },
  ].filter((item) => item.enabled && status.value?.address),
);
const example = computed(() => {
  const headers = status.value?.config.require_key
    ? { Authorization: "Bearer <API_KEY>" }
    : undefined;
  return JSON.stringify(
    {
      mcpServers: {
        ottertrove: { type: "http", url: base.value + "/mcp", headers },
      },
    },
    null,
    2,
  );
});
function message(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}
function discard() {
  if (status.value) draft.value = { ...status.value.config };
  failure.value = "";
  conflict.value = false;
}
async function load() {
  if (busy.value) return;
  busy.value = true;
  try {
    status.value = await request<Status>(path);
    discard();
  } catch (cause) {
    failure.value = message(cause);
  } finally {
    busy.value = false;
  }
}
watch(
  () => props.active,
  async (active) => {
    if (active && !dirty.value) await load();
    if (!active) {
      keyDialog.value?.close();
      secret.value = "";
    }
  },
  { immediate: true },
);
let decide: ((confirmed: boolean) => void) | undefined;
function finishDecision(confirmed: boolean) {
  decide?.(confirmed);
  decide = undefined;
}
onBeforeUnmount(() => {
  finishDecision(false);
  secret.value = "";
});
async function save(report?: (detail: string) => void) {
  if (busy.value || !draft.value || !status.value) return false;
  if (invalidPort.value) {
    report?.("请输入有效的监听端口。");
    return false;
  }
  busy.value = true;
  failure.value = "";
  conflict.value = false;
  try {
    if (insecure.value) {
      confirmDialog.value!.returnValue = "";
      confirmDialog.value!.showModal();
      if (!(await new Promise<boolean>((resolve) => (decide = resolve))))
        return false;
    }
    status.value = await request<Status>(path, {
      method: "PUT",
      body: JSON.stringify({
        config: draft.value,
        revision: status.value.revision,
        confirm_insecure: !!insecure.value,
      }),
    });
    discard();
    toast.success("外部应用设置已保存。");
    return true;
  } catch (cause) {
    failure.value = message(cause);
    conflict.value = cause instanceof ApiError && cause.status === 409;
    report?.(failure.value);
    return false;
  } finally {
    busy.value = false;
  }
}
defineExpose({ save, discard });
async function create() {
  if (busy.value || !name.value.trim()) return;
  busy.value = true;
  keyError.value = "";
  try {
    const result = await request<components["schemas"]["CreatedKey"]>(
      path + "/keys",
      { method: "POST", body: JSON.stringify({ name: name.value.trim() }) },
    );
    status.value!.keys.push(result.info);
    name.value = "";
    secret.value = result.key;
    await nextTick();
    keyDialog.value?.showModal();
  } catch (cause) {
    keyError.value = message(cause);
  } finally {
    busy.value = false;
  }
}
async function revoke() {
  if (busy.value || !target.value) return;
  busy.value = true;
  keyError.value = "";
  try {
    await requestResponse(path + "/keys/" + target.value.id, {
      method: "DELETE",
    });
    status.value!.keys = status.value!.keys.filter(
      (key) => key.id !== target.value!.id,
    );
    toast.success("已撤销密钥「" + target.value.name + "」。");
  } catch (cause) {
    keyError.value = message(cause);
  } finally {
    busy.value = false;
    revokeDialog.value?.close();
  }
}
const copied = ref(false);
async function copy(value: string, key = false) {
  try {
    if (navigator.clipboard) await navigator.clipboard.writeText(value);
    else {
      const el = document.createElement("textarea");
      el.value = value;
      (key ? keyDialog.value! : document.body).append(el);
      try {
        el.select();
        if (!document.execCommand("copy")) throw Error();
      } finally {
        el.remove();
      }
    }
    if (key) copied.value = true;
    else toast.success("已复制到剪贴板。");
  } catch {
    if (key) keyDialog.value?.querySelector("textarea")?.select();
    else toast.error("无法访问剪贴板，请手动复制。");
  }
}
const date = (seconds?: number | null) =>
  seconds
    ? new Date(seconds * 1000).toLocaleString("zh-CN", { hour12: false })
    : "从未使用";
</script>

<template>
  <section v-show="active" class="external" aria-label="外部应用设置">
    <SettingsPanelHeader title="外部应用" icon="plug">
      <span
        v-if="status"
        class="state"
        :class="{ online: status.address }"
        role="status"
        >{{
          status.address ? "运行中" : status.error ? "启动失败" : "已停止"
        }}</span
      >
      <button
        class="quiet"
        type="button"
        :disabled="busy || dirty"
        aria-label="刷新运行状态和密钥"
        @click="load"
      >
        <AppIcon name="refresh" />
      </button>
    </SettingsPanelHeader>
    <p v-if="busy && !status" role="status">正在读取接入设置…</p>
    <div v-if="failure || status?.error" class="feedback error" role="alert">
      <span>{{ failure || status?.error }}</span>
      <button v-if="conflict || !status" type="button" @click="load">
        {{ dirty ? "放弃修改并重新读取" : "重新读取" }}
      </button>
      <button
        v-else-if="status.error"
        type="button"
        :disabled="busy"
        @click="save()"
      >
        重试启动
      </button>
    </div>
    <template v-if="draft && status">
      <form @submit.prevent="emit('submit')">
        <fieldset :disabled="busy" aria-label="服务和访问范围">
          <label class="toggle"
            ><input type="checkbox" v-model="draft.http" />启用 HTTP API</label
          >
          <label class="toggle"
            ><input type="checkbox" v-model="draft.mcp" />启用 MCP</label
          >
          <label class="port"
            >监听端口<input
              type="number"
              min="1"
              max="65535"
              required
              v-model.number="draft.port"
              :aria-invalid="invalidPort"
              aria-describedby="port-info"
          /></label>
          <label class="toggle"
            ><input type="checkbox" v-model="draft.remote" />允许远程访问</label
          >
          <p
            id="port-info"
            class="wide settings-help"
            :class="{ invalid: invalidPort }"
          >
            {{
              invalidPort
                ? "端口须为 1–65535 的整数。"
                : draft.remote
                  ? "监听所有 IPv4 地址。远程连接建议使用 HTTPS 反向代理。"
                  : "仅允许引擎所在主机直接连接。"
            }}{{ desktop ? "退出片獭后服务停止。" : "" }}
          </p>
        </fieldset>
        <fieldset :disabled="busy" aria-label="密钥验证">
          <label class="toggle"
            ><input type="checkbox" v-model="draft.require_key" />启用 API Key
            验证</label
          >
          <label class="toggle" :class="{ muted: !draft.require_key }"
            ><input
              type="checkbox"
              :disabled="!draft.require_key"
              v-model="draft.require_local_key"
            />本机访问也需要验证</label
          >
          <p v-if="!draft.require_key" class="wide warning-text">
            能连接服务的应用都可以修改整理规则、移动文件和重写媒体信息。
          </p>
          <p v-else-if="!status.keys.length" class="wide warning-text">
            尚无可用密钥。需要验证的请求将被拒绝。
          </p>
        </fieldset>
      </form>
      <div v-if="endpoints.length" class="block">
        <h3>连接地址</h3>
        <div class="endpoint" v-for="item in endpoints" :key="item.title">
          <span>{{ item.title }}</span
          ><code>{{ base + item.suffix }}</code>
          <button
            class="quiet"
            type="button"
            :aria-label="'复制 ' + item.title + ' 地址'"
            @click="copy(base + item.suffix)"
          >
            <AppIcon name="copy" />
          </button>
        </div>
        <details class="settings-details">
          <summary>客户端配置示例<AppIcon name="chevron-down" /></summary>
          <p class="settings-help">
            本机地址指运行引擎的主机。远程连接请替换主机地址。
          </p>
          <pre v-if="status.config.http">
curl {{ status.config.require_key ? '-H "X-API-Key: &lt;API_KEY&gt;" ' : ""
            }}{{ base }}/v1/health</pre
          >
          <pre v-if="status.config.mcp">{{ example }}</pre>
        </details>
      </div>
      <div class="block">
        <h3>
          API Key <span class="count">{{ status.keys.length }}</span>
        </h3>
        <p class="settings-help" id="key-help">
          每把密钥都能通过 HTTP API 和 MCP 执行完整整理流程。
        </p>
        <form class="new-key" @submit.prevent="create">
          <input
            v-model="name"
            aria-label="密钥名称"
            placeholder="密钥名称，例如 NAS 自动整理"
            maxlength="80"
            required
            :disabled="busy"
            aria-describedby="key-help"
          />
          <button type="submit" :disabled="!name.trim() || busy">
            <AppIcon name="plus" />创建密钥
          </button>
        </form>
        <p v-if="keyError" class="invalid" role="alert">{{ keyError }}</p>
        <div class="key-row" v-for="key in status.keys" :key="key.id">
          <div>
            <strong>{{ key.name }}</strong>
            <div class="settings-help dates">
              <span>创建于 {{ date(key.created_at) }}</span
              ><span>{{
                key.last_used_at
                  ? "最近使用 " + date(key.last_used_at)
                  : "从未使用"
              }}</span>
            </div>
          </div>
          <button
            class="text-action"
            type="button"
            :disabled="busy"
            :aria-label="'撤销密钥 ' + key.name"
            @click="
              target = key;
              revokeDialog?.showModal();
            "
          >
            撤销
          </button>
        </div>
      </div>
    </template>
    <dialog
      ref="keyDialog"
      class="confirm-dialog"
      aria-labelledby="created-title"
      @close="
        secret = '';
        copied = false;
      "
    >
      <h2 id="created-title">密钥已创建</h2>
      <p>完整密钥只显示这一次，请立即复制并妥善保管。</p>
      <textarea
        readonly
        aria-label="新 API Key"
        rows="4"
        :value="secret"
        @focus="($event.target as HTMLTextAreaElement).select()"
      ></textarea>
      <div class="dialog-actions">
        <button type="button" @click="keyDialog?.close()">关闭</button>
        <button class="primary" type="button" @click="copy(secret, true)">
          {{ copied ? "已复制" : "复制密钥" }}
        </button>
      </div>
    </dialog>
    <dialog
      ref="confirmDialog"
      class="confirm-dialog"
      aria-labelledby="remote-title"
      @close="finishDecision(confirmDialog?.returnValue === 'yes')"
    >
      <h2 id="remote-title">允许远程免验证访问？</h2>
      <p>任何能连接服务的客户端都能修改整理规则、移动文件和重写媒体信息。</p>
      <div class="dialog-actions">
        <button autofocus @click="confirmDialog?.close()">取消</button
        ><button class="danger" @click="confirmDialog?.close('yes')">
          允许免验证访问
        </button>
      </div>
    </dialog>
    <dialog
      ref="revokeDialog"
      class="confirm-dialog"
      aria-labelledby="revoke-title"
      @close="target = undefined"
    >
      <h2 id="revoke-title">撤销密钥「{{ target?.name }}」？</h2>
      <p>使用此密钥的应用将无法再通过验证。已提交的任务会继续执行。</p>
      <div class="dialog-actions">
        <progress v-if="busy" aria-label="撤销密钥"/>
        <button autofocus :disabled="busy" @click="revokeDialog?.close()">
          取消</button
        ><button class="danger" :disabled="busy" @click="revoke">
          确认撤销
        </button>
      </div>
    </dialog>
  </section>
</template>
<style scoped>
.external {
  overflow-wrap: anywhere;
}
.state,
.toggle,
.port,
.dates,
.new-key,
.key-row {
  display: flex;
  align-items: center;
  gap: var(--space-3);
}
.state,
.count,
.muted {
  color: var(--muted);
  font-size: var(--text-sm);
}
.state::before {
  content: "";
  inline-size: var(--space-2);
  block-size: var(--space-2);
  border-radius: 50%;
  background: currentColor;
}
.online {
  color: var(--success);
}
fieldset {
  min-inline-size: 0;
  border: 0;
  padding: 0;
  margin: 0;
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--space-3) var(--space-6);
}
.toggle {
  cursor: pointer;
  min-block-size: var(--control-h);
  flex-direction: row;
}
.toggle input {
  margin: 0;
  width: var(--icon);
  height: var(--icon);
  flex: none;
}
.port {
  flex-direction: row;
  flex-wrap: wrap;
}
.port input {
  width: 7rem;
}
.wide {
  grid-column: 1/-1;
}
.block,
fieldset + fieldset {
  margin-block-start: var(--space-5);
  padding-block-start: var(--space-5);
  border-block-start: 1px solid var(--hairline);
}
.block {
  display: grid;
  gap: var(--space-3);
  grid-template-columns: minmax(0, 1fr);
}
h3 {
  font-size: var(--text-md);
  font-weight: var(--weight-semibold);
}
.count {
  margin-inline-start: var(--space-2);
}
.invalid {
  color: var(--danger);
}
.warning-text {
  color: var(--warning);
  font-size: var(--text-sm);
}
.feedback {
  margin-block-end: var(--space-4);
}
.endpoint {
  display: grid;
  grid-template-columns: 5.5rem minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--space-2);
}
.endpoint code,
pre,
textarea {
  font-size: var(--text-sm);
  font-family: var(--font-mono, monospace);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  min-inline-size: 0;
}
pre {
  background: var(--subtle);
  padding: var(--space-3);
  border-radius: var(--radius-sm);
}
textarea {
  width: 100%;
  margin-block-start: var(--space-4);
}
.new-key input,
.key-row > div {
  min-inline-size: 0;
  flex: 1;
}
.key-row {
  padding-block-start: var(--space-3);
  border-block-start: 1px solid var(--hairline);
}
.key-row button {
  color: var(--danger);
}
.dates {
  flex-wrap: wrap;
  gap: var(--space-1) var(--space-4);
  margin-block-start: var(--space-1);
}
@container settings-panel (max-width:32rem) {
  fieldset {
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-2);
  }
  .endpoint {
    grid-template-columns: minmax(0, 1fr) auto;
  }
  .endpoint code {
    grid-column: 1;
  }
  .endpoint button {
    grid-column: 2;
    grid-row: 1/3;
  }
  .new-key {
    flex-wrap: wrap;
  }
  .new-key input {
    flex-basis: 12rem;
  }
}
</style>
