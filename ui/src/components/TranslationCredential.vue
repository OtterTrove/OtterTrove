<script setup lang="ts">
import { computed, nextTick, ref } from "vue";
import { useQuery, useQueryClient } from "@tanstack/vue-query";
import { request } from "../api";
import type { components } from "../generated/api";
import { useToast } from "../toast";

const props = defineProps<{ engine: string }>();
type Status = components["schemas"]["TranslationCredentialStatus"];
const cache = useQueryClient();
const toast = useToast();
const queryKey = computed(() => ["translation-credential", props.engine]);
const path = computed(() => "/settings/translation-credential/" + props.engine);
const query = useQuery({
  queryKey,
  queryFn: () => request<Status>(path.value),
});
const key = ref("");
const error = ref("");
const busy = ref<"PUT" | "DELETE">();
const confirmation = ref<HTMLDialogElement>();
const input = ref<HTMLInputElement>();

async function update(method: "PUT" | "DELETE") {
  if (busy.value || (method === "PUT" && !key.value.trim())) return;
  busy.value = method;
  error.value = "";
  try {
    await cache.cancelQueries({ queryKey: queryKey.value });
    const status = await request<Status>(
      path.value,
      method === "PUT"
        ? { method, body: JSON.stringify({ key: key.value.trim() }) }
        : { method },
    );
    cache.setQueryData(queryKey.value, status);
    key.value = "";
    confirmation.value?.close();
    toast.success(method === "PUT" ? "翻译密钥已保存。" : "翻译密钥已移除。");
    if (method === "DELETE") {
      busy.value = undefined;
      await nextTick();
      input.value?.focus();
    }
  } catch (cause) {
    error.value = cause instanceof Error ? cause.message : String(cause);
  } finally {
    busy.value = undefined;
  }
}
</script>

<template>
  <div class="settings-field translation-credential">
    <div class="credential-heading">
      <label for="translation-key">翻译密钥</label>
      <span
        v-if="query.data.value?.configured"
        class="settings-help"
        role="status"
        >已保存</span
      >
    </div>
    <div class="credential-actions">
      <input
        id="translation-key"
        ref="input"
        v-model="key"
        type="password"
        spellcheck="false"
        autocomplete="new-password"
        maxlength="4096"
        placeholder="输入当前引擎的密钥"
        :disabled="!!busy"
        aria-describedby="translation-key-help"
        @keydown.enter.prevent="!$event.isComposing && update('PUT')"
      />
      <button
        type="button"
        :disabled="!!busy || !key.trim()"
        @click="update('PUT')"
      >
        {{ busy === "PUT" ? "保存中…" : "保存密钥" }}
      </button>
      <button
        v-if="query.data.value?.configured"
        type="button"
        :disabled="!!busy"
        @click="
          error = '';
          confirmation?.showModal();
        "
      >
        移除密钥
      </button>
    </div>
    <p id="translation-key-help" class="settings-help">
      密钥按引擎独立保存，不写入数据库备份。
    </p>
    <div v-if="query.error.value" class="settings-help">
      <span role="alert">无法读取密钥状态。</span>
      <button type="button" class="text-action" @click="query.refetch()">
        重试
      </button>
    </div>
    <p v-if="error && !confirmation?.open" class="feedback error" role="alert">
      {{ error }}
    </p>
    <dialog
      ref="confirmation"
      class="confirm-dialog"
      aria-labelledby="translation-remove-title"
      aria-describedby="translation-remove-help"
      @cancel="busy && $event.preventDefault()"
      @close="error = ''"
    >
      <progress v-if="busy" aria-label="正在移除密钥"/>
      <h2 id="translation-remove-title">移除翻译密钥</h2>
      <p id="translation-remove-help">
        当前引擎需要密钥的请求会失败，直到重新保存密钥。
      </p>
      <p v-if="error" class="feedback error" role="alert">{{ error }}</p>
      <div class="dialog-actions">
        <button
          type="button"
          autofocus
          :disabled="!!busy"
          @click="confirmation?.close()"
        >
          取消
        </button>
        <button
          type="button"
          class="danger"
          :disabled="!!busy"
          @click="update('DELETE')"
        >
          {{ busy ? "移除中…" : "确认移除" }}
        </button>
      </div>
    </dialog>
  </div>
</template>

<style scoped>
.credential-heading,
.credential-actions {
  display: flex;
  flex-direction: row;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--space-3);
}
.credential-actions input {
  flex: 1 0 min(100%, 14rem);
}
.credential-actions button {
  white-space: nowrap;
}
.translation-credential dialog .feedback.error {
  color: var(--danger);
}
</style>
