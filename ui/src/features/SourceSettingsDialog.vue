<script setup lang="ts">
import { onMounted, ref } from "vue";
import { request, type Source } from "../api";
import { useToast } from "../toast";
import type { Snapshot, SourceOption } from "./useSourceSettings";
const props = defineProps<{
  source: Source;
  snapshot: Snapshot;
  saveOption: (
    base: Snapshot,
    id: string,
    option: SourceOption,
  ) => Promise<Snapshot | undefined>;
}>();
const emit = defineEmits<{ close: []; credentials: [] }>();
const dialog = ref<HTMLDialogElement>(),
  toast = useToast();
// Match the settings revision the user saw when opening the editor.
let base = props.snapshot;
const option = base.settings.source_options?.[props.source.id];
const interval = ref(option?.minimum_interval_ms ?? 0),
  extra = ref(option?.extra_requests ?? false);
const cookies = ref(""),
  cookieError = ref(""),
  error = ref(""),
  busy = ref(false);
onMounted(() => dialog.value?.showModal());
async function save() {
  if (busy.value) return;
  busy.value = true;
  error.value = "";
  try {
    const saved = await props.saveOption(base, props.source.id, {
      minimum_interval_ms: interval.value,
      extra_requests: extra.value,
    });
    if (saved) {
      base = saved;
      if (!cookies.value.trim()) dialog.value?.close();
    }
  } catch (e) {
    error.value =
      (e instanceof Error ? e.message : String(e)) +
      " 请关闭后重新打开设置以读取最新值。";
    if (!dialog.value?.open) toast.failed("更新来源设置",e);
  } finally {
    busy.value = false;
  }
}
const confirmClear = ref(false);
async function clearCredentials() {
  busy.value = true;
  cookieError.value = "";
  try {
    await request(`/sources/${props.source.id}/credentials`, {
      method: "DELETE",
    });
    cookies.value = "";
    confirmClear.value = false;
    emit("credentials");
    toast.success("已清除此来源的凭据。");
  } catch (e) {
    cookieError.value = e instanceof Error ? e.message : String(e);
    if (!dialog.value?.open) toast.failed("更新来源设置",e);
  } finally {
    busy.value = false;
  }
}
async function saveCookies() {
  if (busy.value || !cookies.value.trim()) return;
  let value;
  try {
    value = JSON.parse(cookies.value);
  } catch {
    value = null;
  }
  if (
    !value ||
    Array.isArray(value) ||
    typeof value !== "object" ||
    Object.values(value).some((v) => typeof v !== "string")
  ) {
    cookieError.value = "Cookie 必须是字符串键值 JSON 对象。";
    return;
  }
  busy.value = true;
  cookieError.value = "";
  try {
    await request(`/sources/${props.source.id}/credentials`, {
      method: "PUT",
      body: JSON.stringify({ cookies: value }),
    });
    cookies.value = "";
    emit("credentials");
    toast.success(`${props.source.id} 的凭据已保存，输入已清空。`);
  } catch (e) {
    cookieError.value = e instanceof Error ? e.message : String(e);
    if (!dialog.value?.open) toast.failed("更新来源设置",e);
  } finally {
    busy.value = false;
  }
}
</script>
<template>
  <dialog
    ref="dialog"
    class="confirm-dialog source-settings-dialog"
    aria-labelledby="source-settings-title"
    @close="emit('close')"

  >
    <div class="section-heading">
      <h2 id="source-settings-title">{{ source.id }} 设置</h2>
      <button type="button" @click="dialog?.close()">
        {{busy?"后台继续":"关闭"}}
      </button>
    </div>
    <progress v-if="busy" aria-label="正在更新来源设置"/>
    <form @submit.prevent="save">
      <h3>请求策略</h3>
      <small class="muted">适用于使用此来源的所有标识类型。</small>
      <label
        >请求间隔（毫秒）<input
          type="number"
          min="0"
          max="60000"
          step="1"
          required
          v-model.number="interval"
      /></label>
      <label v-if="source.capabilities.extra_requests" class="checkbox-label"
        ><input type="checkbox" v-model="extra" />启用额外抓取</label
      >
      <p v-if="error" role="alert" class="feedback error">{{ error }}</p>
      <button class="primary" :disabled="busy">保存请求策略</button>
    </form>
    <form @submit.prevent="saveCookies">
      <h3>来源凭据</h3>
      <div v-if="source.credentials_saved_at">
        <small
          >已保存于
          {{
            new Date(source.credentials_saved_at * 1000).toLocaleString()
          }}</small
        >
        <button
          v-if="!confirmClear"
          type="button"
          class="text-action"
          @click="confirmClear = true"
        >
          清除凭据
        </button>
        <template v-else
          ><p>清除后，新任务将不再使用这份凭据。</p>
          <button type="button" :disabled="busy" @click="clearCredentials">
            确认清除
          </button>
          <button type="button" :disabled="busy" @click="confirmClear = false">
            保留凭据
          </button>
        </template>
      </div>
      <small class="muted"
        >手动导入只用于该来源的指定主机，不读取日常浏览器。</small
      >
      <label
        >Cookie 键值 JSON<textarea
          v-model="cookies"
          rows="3"
          autocomplete="off"
          spellcheck="false"
          :aria-invalid="!!cookieError"
          :aria-describedby="cookieError ? 'cookie-error' : undefined"
          @input="cookieError = ''"
          placeholder='{"session": "…"}'
        />
      </label>
      <p
        v-if="cookieError"
        id="cookie-error"
        role="alert"
        class="feedback error"
      >
        {{ cookieError }}
      </p>
      <button :disabled="busy || !cookies.trim()">保存该来源凭据</button>
    </form>
  </dialog>
</template>
<style scoped>
form {
  display: grid;
  gap: var(--space-4);
  margin-top: var(--space-5);
  padding-top: var(--space-5);
  border-top: 1px solid var(--border);
}
form button {
  justify-self: start;
}
</style>
