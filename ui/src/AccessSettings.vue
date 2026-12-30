<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { request, ApiError, updatePassword, type AuthStatus } from "./api";
import SettingsPanelHeader from "./components/SettingsPanelHeader.vue";
import { useSessionEnabled } from "./session";
import { useToast } from "./toast";

const emit = defineEmits<{ dirty: [value: boolean]; submit: [] }>();
const props = defineProps<{ active: boolean }>();
const toast = useToast();
const original = ref(false),
  passwordInput = ref<HTMLInputElement>(),
  heading = ref<InstanceType<typeof SettingsPanelHeader>>();
const ready = ref(false),
  loading = ref(false),
  busy = ref(false),
  allow = ref(false),
  hasPassword = ref(false),
  localAvailable = ref(false),
  password = ref(""),
  loadError = ref(""),
  saveError = ref(""),
  fieldError = ref("");
const sessionEnabled = useSessionEnabled();
const dialog = ref<HTMLDialogElement>(),
  action = ref<"change" | "remove">("change"),
  currentPassword = ref(""),
  newPassword = ref(""),
  confirmation = ref(""),
  passwordBusy = ref(false),
  passwordError = ref("");
const dirty = computed(
  () => ready.value && (allow.value !== original.value || !!password.value),
);
const passwordRequired = computed(() => !allow.value && !hasPassword.value);
let pendingLoad: Promise<void> | undefined;
watch(dirty, (v) => emit("dirty", v), { flush: "sync" });
watch([allow, password], () => {
  fieldError.value = "";
  saveError.value = "";
});
function discard() {
  allow.value = original.value;
  password.value = "";
  fieldError.value = "";
  saveError.value = "";
}
defineExpose({ save, discard });
function loadAccess() {
  return (pendingLoad ??= refreshAccess());
}
async function refreshAccess() {
  loading.value = true;
  loadError.value = "";
  try {
    const s = await request<AuthStatus>("/auth/status");
    if (!ready.value || allow.value === original.value)
      allow.value = s.allow_local;
    original.value = s.allow_local;
    hasPassword.value = s.has_password;
    localAvailable.value = s.local_available;
    if (hasPassword.value) password.value = "";
    ready.value = true;
  } catch (e) {
    loadError.value = e instanceof Error ? e.message : String(e);
  } finally {
    loading.value = false;
    pendingLoad = undefined;
  }
}
async function retryAccess() {
  await loadAccess();
  if (!loadError.value && props.active) {
    await nextTick();
    heading.value?.focus();
  }
}
async function save(report?: (detail: string) => void) {
  if (pendingLoad) await pendingLoad;
  if (!dirty.value) return true;
  if (busy.value || passwordBusy.value) return false;
  if (loadError.value) {
    report?.(loadError.value);
    return false;
  }
  saveError.value = "";
  fieldError.value = "";
  if (passwordRequired.value && !password.value) {
    fieldError.value = "设置密码后才能关闭本机免密访问。";
  } else if (new TextEncoder().encode(password.value).length > 256) {
    fieldError.value = "密码最多 256 字节。";
  }
  if (fieldError.value) {
    report?.(fieldError.value);
    await nextTick();
    passwordInput.value?.focus();
    return false;
  }
  busy.value = true;
  try {
    await request("/auth/access", {
      method: "PUT",
      body: JSON.stringify({
        allow_local: allow.value,
        password: password.value || undefined,
      }),
    });
    original.value = allow.value;
    if (password.value) hasPassword.value = true;
    password.value = "";
    toast.success("登录设置已保存。");
    window.dispatchEvent(new Event("access-policy-changed"));
    return true;
  } catch (e) {
    if (e instanceof ApiError && e.status === 400) saveError.value = e.message;
    else toast.failed("保存登录设置", e);
    report?.(saveError.value || "登录设置保存失败");
    return false;
  } finally {
    busy.value = false;
  }
}

function clearPasswordForm() {
  currentPassword.value = newPassword.value = confirmation.value = "";
  passwordError.value = "";
}

function openPasswordDialog(next: "change" | "remove") {
  clearPasswordForm();
  action.value = next;
  dialog.value?.showModal();
}

watch(
  () => props.active && sessionEnabled.value,
  (visible) => {
    if (visible) void loadAccess();
    else dialog.value?.close();
  },
  { immediate: true },
);

async function submitPassword() {
  if (passwordBusy.value) return;
  passwordError.value = "";
  const changing = action.value === "change";
  if (changing && newPassword.value !== confirmation.value) {
    passwordError.value = "两次输入的新密码不一致。";
    return;
  }
  if (changing && new TextEncoder().encode(newPassword.value).length > 256) {
    passwordError.value = "新密码最多 256 字节。";
    return;
  }
  passwordBusy.value = true;
  try {
    const current_password = currentPassword.value;
    const status = await updatePassword(
      changing
        ? {
            action: "change",
            current_password,
            new_password: newPassword.value,
          }
        : { action: "remove", current_password },
    );
    if (!changing || allow.value === original.value)
      allow.value = status.allow_local;
    original.value = status.allow_local;
    hasPassword.value = status.has_password;
    dialog.value?.close();
    toast.success(
      changing ? "管理员密码已修改。" : "管理员密码已移除，已开启本机免密。",
    );
    window.dispatchEvent(
      new CustomEvent("password-updated", { detail: status }),
    );
    if (!changing) {
      await nextTick();
      heading.value?.focus();
    }
  } catch (e) {
    if (e instanceof ApiError && e.status === 409) await loadAccess();
    if (dialog.value?.open)
      passwordError.value = e instanceof Error ? e.message : String(e);
  } finally {
    passwordBusy.value = false;
  }
}
</script>
<template>
  <form
    v-show="active"
    class="access-form"
    novalidate
    @submit.prevent="emit('submit')"
  >
    <SettingsPanelHeader ref="heading" title="登录与访问" icon="lock" />
    <fieldset
      v-if="ready"
      class="access-fields"
      :disabled="loading || !!loadError || busy || passwordBusy"
      :aria-busy="loading"
      aria-label="登录选项"
    >
      <label class="access-row local-access-row">
        <span class="access-copy">
          <span id="local-access-label" class="access-label"
            >允许本机免密访问</span
          >
          <span id="local-access-help" class="access-help"
            >开启后，本机可直接进入工作台。</span
          >
        </span>
        <input
          v-model="allow"
          type="checkbox"
          aria-labelledby="local-access-label"
          aria-describedby="local-access-help"
        />
      </label>
      <section
        class="access-row password-row"
        aria-labelledby="admin-password-title"
      >
        <div class="access-copy">
          <div class="password-heading">
            <h3 id="admin-password-title" class="access-label">管理员密码</h3>
            <span class="password-status" :class="{ 'is-set': hasPassword }">
              {{ hasPassword ? "已设置" : "尚未设置" }}
            </span>
          </div>
          <p id="admin-password-help" class="access-help">
            {{
              hasPassword
                ? "其他设备登录时需输入此密码。"
                : "设置密码后，其他设备才能登录。"
            }}
          </p>
        </div>
        <div v-if="hasPassword" class="access-control">
          <div class="password-actions">
            <button type="button" @click="openPasswordDialog('change')">
              修改密码
            </button>
            <button
              type="button"
              class="danger password-remove"
              :disabled="!localAvailable"
              :aria-describedby="
                localAvailable ? undefined : 'remove-password-help'
              "
              @click="openPasswordDialog('remove')"
            >
              移除密码
            </button>
          </div>
          <p
            v-if="!localAvailable"
            id="remove-password-help"
            class="access-help"
          >
            仅可在主机本机移除密码。
          </p>
        </div>
        <div v-else class="access-control">
          <label for="access-new-password" class="access-input-label">
            新密码
            <span
              v-if="passwordRequired"
              class="access-required"
              aria-hidden="true"
              >必填</span
            >
          </label>
          <input
            id="access-new-password"
            ref="passwordInput"
            v-model="password"
            type="password"
            autocomplete="new-password"
            :required="passwordRequired"
            :aria-invalid="fieldError ? 'true' : undefined"
            :aria-describedby="
              fieldError ? 'access-password-error' : 'admin-password-help'
            "
          />
          <p
            v-if="fieldError"
            id="access-password-error"
            class="access-error"
            role="alert"
          >
            {{ fieldError }}
          </p>
        </div>
      </section>
    </fieldset>
    <div v-if="(!ready && loading) || loadError" class="access-state">
      <p v-if="loading" class="access-help" role="status">正在读取登录设置…</p>
      <template v-else>
        <div class="access-copy" role="alert">
          <p class="access-label">无法读取登录设置</p>
          <p class="access-help">{{ loadError }}</p>
        </div>
        <button type="button" @click="retryAccess">重新读取</button>
      </template>
    </div>
    <p v-if="saveError" class="feedback error access-save-error" role="alert">
      {{ saveError }}
    </p>
  </form>
  <dialog
    ref="dialog"
    class="confirm-dialog password-dialog"
    aria-labelledby="password-dialog-title"
    aria-describedby="password-dialog-help"
    :aria-busy="passwordBusy"
    @cancel="passwordBusy && $event.preventDefault()"
    @close="clearPasswordForm"
  >
    <form class="password-dialog-form" @submit.prevent="submitPassword">
      <header class="password-dialog-header">
        <h2 id="password-dialog-title">
          {{ action === "change" ? "修改管理员密码" : "移除管理员密码" }}
        </h2>
        <p id="password-dialog-help" class="access-help">
          {{
            action === "change"
              ? "其他已登录的设备需要用新密码重新登录。"
              : "移除后会开启本机免密并结束现有密码会话。重新设置密码前，其他设备无法登录。"
          }}
        </p>
      </header>
      <progress v-if="passwordBusy" aria-label="正在更新密码"/>
      <fieldset class="settings-fields" :disabled="passwordBusy">
        <label
          >当前密码<input
            v-model="currentPassword"
            type="password"
            autocomplete="current-password"
            required
            autofocus
        /></label>
        <template v-if="action === 'change'">
          <label
            >新密码<input
              v-model="newPassword"
              type="password"
              autocomplete="new-password"
              required
          /></label>
          <label
            >确认新密码<input
              v-model="confirmation"
              type="password"
              autocomplete="new-password"
              required
          /></label>
        </template>
      </fieldset>
      <p v-if="passwordError" class="access-error" role="alert">
        {{ passwordError }}
      </p>
      <div class="dialog-actions">
        <button type="button" :disabled="passwordBusy" @click="dialog?.close()">
          取消
        </button>
        <button
          type="submit"
          :class="action === 'change' ? 'primary' : 'danger'"
          :disabled="passwordBusy"
        >
          {{
            passwordBusy
              ? "正在处理…"
              : action === "change"
                ? "修改密码"
                : "确认移除"
          }}
        </button>
      </div>
    </form>
  </dialog>
</template>

<style scoped>
.access-form {
  container-type: inline-size;
}
.access-fields {
  margin: 0;
  padding: 0;
  min-inline-size: 0;
  border: 0;
}
.access-row,
.access-state {
  border-block-start: 1px solid var(--hairline);
  padding-block: var(--space-5);
}
.access-row:last-child,
.access-state:last-child {
  padding-block-end: 0;
}
.access-form > .settings-panel-header + .access-state,
.access-fields > .access-row:first-child {
  border-block-start: 0;
  padding-block-start: 0;
}
.access-copy {
  display: grid;
  gap: var(--space-2);
  min-inline-size: 0;
}
.access-label {
  font-size: var(--text-md);
  line-height: var(--leading-md);
  font-weight: var(--weight-semibold);
}
.access-help,
.access-error {
  font-size: var(--text-sm);
  line-height: var(--leading-sm);
  font-weight: var(--weight-regular);
  overflow-wrap: anywhere;
}
.access-help {
  color: var(--muted);
}
.access-error,
.access-required {
  color: var(--danger);
}
.local-access-row {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--space-4);
  transition: background-color var(--duration-fast) var(--ease-standard);
}
.local-access-row:has(input:enabled) {
  cursor: pointer;
}
.local-access-row:has(input:enabled):hover {
  background: var(--subtle);
}
.local-access-row input {
  inline-size: var(--icon);
  block-size: var(--icon);
  margin: 0 var(--space-2);
}
.password-row {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(13rem, 17rem);
  align-items: start;
  gap: var(--space-4) var(--space-6);
}
.password-heading {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-2) var(--space-3);
}
.password-status {
  display: inline-flex;
  align-items: center;
  gap: var(--space-2);
  font-size: var(--text-xs);
  line-height: var(--leading-xs);
  color: var(--warning);
}
.password-status.is-set {
  color: var(--success);
}
.password-status::before {
  content: "";
  inline-size: var(--space-2);
  block-size: var(--space-2);
  border-radius: var(--radius-round);
  background: currentColor;
}
.access-control {
  display: grid;
  gap: var(--space-2);
  min-inline-size: 0;
}
.access-input-label {
  display: flex;
  flex-direction: row;
  align-items: baseline;
  justify-content: space-between;
  font-size: var(--text-sm);
  line-height: var(--leading-sm);
}
.access-required {
  font-size: var(--text-xs);
}
.access-control input[aria-invalid="true"] {
  border-color: var(--danger);
}
.password-actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: end;
  gap: var(--space-2) var(--space-3);
}
.password-actions .password-remove:enabled:hover {
  background: var(--danger-soft);
  border-color: var(--danger);
}
.password-actions .password-remove:disabled {
  color: var(--disabled-text);
  border-color: var(--border);
}
.password-actions + .access-help {
  text-align: end;
}
.access-state {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-3) var(--space-5);
}
.access-fields + .access-state {
  margin-block-start: var(--space-5);
}
.access-save-error {
  margin-block: var(--space-5) 0;
}
.password-dialog-form {
  display: grid;
  gap: var(--space-5);
}
.password-dialog-header {
  display: grid;
  gap: var(--space-2);
}
.password-dialog .settings-fields {
  gap: var(--space-4);
}
.password-dialog .access-help,
.password-dialog .access-error {
  margin: 0;
}
.password-dialog .access-error {
  color: var(--danger);
}
@container (max-width: 30rem) {
  .password-row {
    grid-template-columns: minmax(0, 1fr);
  }
  .password-actions {
    justify-content: start;
  }
  .password-actions + .access-help {
    text-align: start;
  }
}
</style>
