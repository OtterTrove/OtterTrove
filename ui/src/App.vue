<script setup lang="ts">
import { useToast, setToastSession } from "./toast";
const toast = useToast();
import {
  computed,
  defineAsyncComponent,
  provide,
  nextTick,
  onMounted,
  onUnmounted,
  ref,
  watch,
} from "vue";
import { useQuery, useQueryClient } from "@tanstack/vue-query";
import {
  bootstrap,
  setDesktopSession,
  request,
  subscribe,
  authEvents,
  type AuthStatus,
  type RestoreOutcome,
  type Summary,
} from "./api";
import {
  locationState as route,
  navigate,
  navigationGuard,
  startNavigation,
  lastMediaHash,
} from "./navigation";
import { bytes } from "./domain";
import {
  transfers,
  measuredRange,
  progressKey,
  slowRequests,
  type ActiveJobs,
} from "./progress";
import { previewKey } from "./planApproval";
import PlanApproval from "./features/PlanApproval.vue";
import MediaBatch from "./features/MediaBatch.vue";
import { batchKey } from "./mediaBatch";
import type { MediaItem } from "./api";
import { sessionKey } from "./session";
import { usePreferenceEffects } from "./preferences";
import ToastHost from "./components/ToastHost.vue";
import AppIcon from "./components/AppIcon.vue";
import SidebarTheme from "./components/SidebarTheme.vue";
import WorkspaceSearch from "./components/WorkspaceSearch.vue";
import WorkbenchView from "./features/WorkbenchView.vue";
import MediaView from "./features/MediaView.vue";
import JobsView from "./features/JobsView.vue";
import PlaygroundView from "./features/PlaygroundView.vue";
import SourcesView from "./features/SourcesView.vue";
import LibraryView from "./features/LibraryView.vue";
import ReviewPane from "./ReviewPane.vue";
import PlanView from "./features/PlanView.vue";
import SettingsPane from "./SettingsPane.vue";
import { resolveSettingsSection } from "./settingsSections";

const productName = "片獭 · OtterTrove";
const DesktopTitlebar = defineAsyncComponent(
  () => import("./components/DesktopTitlebar.vue"),
);
const desktopChrome = "__TAURI_INTERNALS__" in window;
if (desktopChrome) document.documentElement.dataset.desktopChrome = "";

const preferences = usePreferenceEffects(),
  cache = useQueryClient();
const ready = ref(false),
  authenticated = ref(false),
  hasEntered = ref(false),
  initialized = ref(true),
  desktop = ref(false);
const allowLocal = ref(false),
  skipPassword = ref(false),
  localAvailable = ref(false),
  automatic = ref(false),
  hasPassword = ref(true);
const password = ref(""),
  showPassword = ref(false),
  setupToken = ref(""),
  startupError = ref(""),
  loginError = ref(""),
  loginBusy = ref(false),
  version = ref("");
const dirty = ref(false),
  menuOpen = ref(false),
  draining = ref(false),
  connection = ref<"connecting" | "connected" | "reconnecting">("connecting");
const restoreNotice = ref<{ message: string; failed: boolean }>();
const editor = ref<{
  save: (report?: (detail: string) => void) => Promise<boolean>;
  discard: () => void;
}>();
const leaveDialog = ref<HTMLDialogElement>(),
  savingBeforeLeave = ref(false),
  leaveSaveError = ref("");
const main = ref<HTMLElement>();
const menuTrigger = ref<HTMLButtonElement>();
const sidebar = ref<HTMLElement>();
const narrowScreen = matchMedia("(max-width: 759px)");
function resetMobileMenu() {
  if (!narrowScreen.matches) menuOpen.value = false;
}
async function closeMobileMenu() {
  menuOpen.value = false;
  await nextTick();
  menuTrigger.value?.focus();
}
async function toggleMobileMenu() {
  menuOpen.value = !menuOpen.value;
  if (menuOpen.value) {
    await nextTick();
    sidebar.value
      ?.querySelector<HTMLElement>('nav [aria-current="page"]')
      ?.focus();
    if (!sidebar.value?.contains(document.activeElement))
      sidebar.value?.querySelector<HTMLElement>("nav a")?.focus();
  }
}
function dismissMobileMenu(event: KeyboardEvent) {
  if (
    menuOpen.value &&
    event.key === "Escape" &&
    !event.defaultPrevented &&
    !document.querySelector("dialog[open]")
  ) {
    void closeMobileMenu();
  }
}
async function followSidebar(path: string) {
  const fromMenu = menuOpen.value;
  if ((await navigate(path)) && fromMenu) {
    menuOpen.value = false;
    await nextTick();
    main.value?.focus();
  }
}
watch(
  () => [route.value.page, route.value.id].join("/"),
  (_next, _last, onCleanup) => {
    const region = main.value;
    if (!region || !authenticated.value) return;
    const css = getComputedStyle(region),
      duration = parseFloat(css.getPropertyValue("--duration-fast"));
    if (!duration || matchMedia("(prefers-reduced-motion: reduce)").matches)
      return;
    const effect = region.animate([{ opacity: 0.88 }, { opacity: 1 }], {
      duration,
      easing: css.getPropertyValue("--ease-out").trim(),
    });
    onCleanup(() => effect.cancel());
  },
  { flush: "post" },
);
let leaveResolve: ((allow: boolean) => void) | undefined;
const refreshKinds = new Set<string>();
let stopNavigation: () => void = () => {},
  stopDesktopListener: () => void = () => {},
  events: AbortController | undefined,
  refreshTimer: ReturnType<typeof setTimeout> | undefined;
const workspace = computed(() => {
  if (desktop.value)
    return {
      label: "桌面工作空间",
      hint: "关闭桌面窗口会停止本机服务。重新打开后可核对任务。",
    };
  if (localAvailable.value)
    return {
      label: "本机浏览器工作空间",
      hint: "关闭浏览器标签页后，任务仍在本机运行。",
    };
  return {
    label: "服务器工作空间",
    hint: "关闭浏览器标签页后，任务仍在服务器上运行。",
  };
});
const enabled = computed(() => ready.value && authenticated.value);
provide(sessionKey, enabled);
watch(enabled, (value) => {
  if (!value) transfers.clear();
});
const mediaBatch = ref<InstanceType<typeof MediaBatch>>();
const selection = ref(new Map<string, MediaItem>());
provide(batchKey, {
  selected: selection,
  open: (action) => mediaBatch.value?.open(action),
  running: computed(() => mediaBatch.value?.running ?? false),
});
watch(enabled, (value) => {
  if (!value) selection.value = new Map();
});
const preview = ref<InstanceType<typeof PlanApproval>>();
provide(
  previewKey,
  (items, onSubmitted) => void preview.value?.open(items, onSubmitted),
);
const summary = useQuery({
  queryKey: ["workspace-summary"],
  queryFn: () =>
    request<Pick<Summary, "job_counts"> & { active?: ActiveJobs }>(
      "/workbench?view=queue",
    ),
  enabled,
  refetchInterval: (q) =>
    q.state.data?.job_counts?.running || q.state.data?.job_counts?.queued
      ? 1000
      : 15000,
});
const activeJobs = computed(() =>
  summary.isError.value ? {} : (summary.data.value?.active ?? {}),
);
provide(progressKey, activeJobs);
const currentProgress = computed(() => {
  const all = Object.values(activeJobs.value);
  return all.length === 1 ? measuredRange(all[0]) : undefined;
});
const pickerAvailable = ref(true);
const running = computed(() => {
  const counts = summary.data.value?.job_counts;
  return counts ? (counts.running || 0) + (counts.queued || 0) : undefined;
});
const nav = [
  { id: "workbench", title: "工作台" },
  { id: "media", title: "文件整理" },
  { id: "library", title: "媒体库" },
  { id: "jobs", title: "任务中心" },
  { id: "playground", title: "模拟刮削" },
  { id: "sources", title: "数据来源" },
  { id: "settings", title: "设置" },
];
const parentPage = computed(() =>
  ["review", "plan"].includes(route.value.page) ? "media" : route.value.page,
);
const pageTitle = computed(
  () => nav.find((item) => item.id === parentPage.value)?.title || "工作空间",
);
const settingsTitle = computed(
  () => resolveSettingsSection(route.value.section).title,
);
watch(
  [pageTitle, authenticated],
  ([title, signedIn]) => {
    document.title = signedIn ? title + " · " + productName : productName;
  },
  { immediate: true },
);
navigationGuard(async (next) => {
  if (!dirty.value) return true;
  if (
    next.page === route.value.page &&
    (next.id === route.value.id || next.page === "settings")
  )
    return true;
  if (leaveResolve) return false;
  leaveSaveError.value = "";
  await nextTick();
  leaveDialog.value?.showModal();
  return new Promise<boolean>((resolve) => {
    leaveResolve = resolve;
  });
});
function finishLeave(allow: boolean) {
  leaveDialog.value?.close();
  const resolve = leaveResolve;
  leaveResolve = undefined;
  if (allow) dirty.value = false;
  resolve?.(allow);
}
async function saveAndLeave() {
  savingBeforeLeave.value = true;
  try {
    leaveSaveError.value = "";
    if (
      await editor.value?.save((detail) => {
        leaveSaveError.value = detail;
      })
    )
      finishLeave(true);
    else if (!leaveSaveError.value)
      leaveSaveError.value =
        "保存未完成，草稿仍保留。请继续编辑，查看并处理页面提示。";
  } finally {
    savingBeforeLeave.value = false;
  }
}
function discardAndLeave() {
  editor.value?.discard();
  finishLeave(true);
}
function applyAuthStatus(auth: AuthStatus) {
  localAvailable.value = auth.local_available;
  automatic.value = auth.automatic;
  hasPassword.value = auth.has_password;
  initialized.value = auth.initialized;
  desktop.value = !!auth.desktop && desktopChrome;
  authenticated.value = auth.authenticated;
  if (auth.authenticated) hasEntered.value = true;
}

async function connect() {
  ready.value = false;
  startupError.value = "";
  try {
    await bootstrap();
    const health = await request<{
      version: string;
      native_picker?: boolean;
    }>("/health");
    version.value = health.version;
    pickerAvailable.value = health.native_picker ?? true;
    applyAuthStatus(await request<AuthStatus>("/auth/status"));
  } catch (error) {
    startupError.value = error instanceof Error ? error.message : String(error);
  } finally {
    ready.value = true;
  }
}
async function restoreFinished(outcome: RestoreOutcome) {
  setDesktopSession();
  authenticated.value = false;
  hasEntered.value = false;
  password.value = "";
  loginError.value = "";
  restoreNotice.value = undefined;
  cache.clear();
  if (outcome.status === "restart_failed") {
    startupError.value = outcome.message;
    return;
  }
  let notice;
  if (outcome.status === "restored") {
    const { recovery_backup, paused_jobs, plans_needing_attention } =
      outcome.report;
    const review = [
      paused_jobs ? `${paused_jobs} 项未完成任务待核对` : "",
      plans_needing_attention
        ? `${plans_needing_attention} 项整理计划待核对`
        : "",
    ]
      .filter(Boolean)
      .join("，");
    notice = {
      failed: false,
      message: `数据库已恢复。${review ? `${review}。` : ""}恢复前的副本已保存到 ${recovery_backup}。`,
    };
  } else {
    notice = { failed: true, message: `恢复数据库失败：${outcome.message}` };
  }
  await connect();
  if (!authenticated.value) restoreNotice.value = notice;
  else if (notice.failed) toast.error(notice.message);
  else toast.success(notice.message);
}
watch(skipPassword, (skip) => {
  if (skip) {
    allowLocal.value = true;
    showPassword.value = false;
  }
});
async function login() {
  showPassword.value = false;
  loginBusy.value = true;
  loginError.value = "";
  try {
    if (!initialized.value) {
      await request("/auth/setup", {
        method: "POST",
        headers: { "x-ottertrove-setup-token": setupToken.value },
        body: JSON.stringify({
          password: skipPassword.value ? null : password.value,
          allow_local: allowLocal.value || skipPassword.value,
        }),
      });
      setupToken.value = "";
      await connect();
      if (authenticated.value) {
        password.value = "";
        return;
      }
    }
    const result = await request<{ session?: string }>("/auth/login", {
      method: "POST",
      body: JSON.stringify({ password: password.value }),
    });
    setDesktopSession(result.session);
    password.value = "";
    setupToken.value = "";
    authenticated.value = true;
    hasEntered.value = true;
  } catch (error) {
    loginError.value = error instanceof Error ? error.message : String(error);
  } finally {
    loginBusy.value = false;
  }
}
async function signOut() {
  if (dirty.value) {
    if (!(await navigate("/workbench"))) return;
  }
  try {
    await request("/auth/logout", { method: "POST" });
    setDesktopSession();
    authenticated.value = false;
    hasEntered.value = false;
    cache.clear();
  } catch (error) {
    toast.failed("退出登录", error);
  }
}
async function expired() {
  if (!authenticated.value) return;
  setDesktopSession();
  authenticated.value = false;
  password.value = "";
  loginError.value =
    "会话已失效，请重新登录。当前未保存内容暂留在此页面内存中。";
  await refreshLoginStatus();
}
let refreshingLogin = false;
async function refreshLoginStatus() {
  if (refreshingLogin) return;
  refreshingLogin = true;
  try {
    const status = await request<AuthStatus>("/auth/status");
    if (loginBusy.value || authenticated.value) return;
    applyAuthStatus(status);
    if (status.authenticated || !status.has_password) loginError.value = "";
  } catch (error) {
    if (!authenticated.value && !loginBusy.value) {
      loginError.value = error instanceof Error ? error.message : String(error);
    }
  } finally {
    refreshingLogin = false;
  }
}

function passwordUpdated(event: Event) {
  const status = (
    event as CustomEvent<Pick<AuthStatus, "allow_local" | "has_password">>
  ).detail;
  hasPassword.value = status.has_password;
  automatic.value = localAvailable.value && status.allow_local;
  restartEvents(authenticated.value);
}

function restartEvents(value: boolean) {
  connection.value = "connecting";
  events?.abort();
  clearTimeout(refreshTimer);
  refreshTimer = undefined;
  refreshKinds.clear();
  if (value) {
    events = new AbortController();
    const { signal } = events;
    void subscribe(
      signal,
      (kind) => {
        refreshKinds.add(kind);
        if (refreshTimer !== undefined) return;
        refreshTimer = setTimeout(() => {
          refreshTimer = undefined;
          if (!signal.aborted) {
            const progressOnly = [...refreshKinds].every(
              (k) => k === "job.progress" || k === "plan.progress",
            );
            refreshKinds.clear();
            const keys = ["job", "plan-journal"];
            void cache.invalidateQueries(
              progressOnly
                ? { predicate: (q) => keys.includes(String(q.queryKey[0])) }
                : {},
            );
          }
        }, 200);
      },
      (state) => {
        if (signal.aborted) return;
        if (connection.value === "connected" && state === "reconnecting")
          toast.warning("实时更新暂停，正在重新连接。");
        connection.value = state;
      },
    );
  }
}
watch(
  authenticated,
  (value) => {
    showPassword.value = false;
    menuOpen.value = false;
    if (value) restoreNotice.value = undefined;
    setToastSession(value);
    restartEvents(value);
  },
  { flush: "sync" },
);
watch(
  () => route.value,
  (value, previous) => {
    menuOpen.value = false;
    if (previous.page === "media") lastMediaHash.value = previous.hash;
    const review = value.page === "review" && value.params.get("batch") === "1";
    const previousFilters = new URLSearchParams(
      lastMediaHash.value.split("?")[1],
    );
    if (
      (!review && value.page !== "media") ||
      (value.page === "media" &&
        ["library", "stage", "phase", "q"].some(
          (key) => value.params.get(key) !== previousFilters.get(key),
        ))
    ) {
      selection.value = new Map();
    }
  },
);
function beforeUnload(event: BeforeUnloadEvent) {
  if (dirty.value) {
    event.preventDefault();
    event.returnValue = "";
  }
}
onMounted(async () => {
  narrowScreen.addEventListener("change", resetMobileMenu);
  window.addEventListener("keydown", dismissMobileMenu);
  stopNavigation = startNavigation();
  authEvents.addEventListener("expired", expired);
  window.addEventListener("beforeunload", beforeUnload);
  window.addEventListener("access-policy-changed", connect);
  window.addEventListener("password-updated", passwordUpdated);
  await connect();
  if (desktopChrome) {
    const { listen } = await import("@tauri-apps/api/event");
    stopDesktopListener = await listen<boolean>(
      "engine-draining",
      ({ payload }) => {
        draining.value = payload;
      },
    );
  }
});
onUnmounted(() => {
  window.removeEventListener("access-policy-changed", connect);
  window.removeEventListener("password-updated", passwordUpdated);
  narrowScreen.removeEventListener("change", resetMobileMenu);
  window.removeEventListener("keydown", dismissMobileMenu);
  stopNavigation();
  stopDesktopListener();
  setToastSession(false);
  events?.abort();
  clearTimeout(refreshTimer);
  authEvents.removeEventListener("expired", expired);
  window.removeEventListener("beforeunload", beforeUnload);
});
</script>
<template>
  <a
    class="skip-link"
    href="#main"
    @click.prevent="($refs.main as HTMLElement)?.focus()"
    >跳到主要内容</a
  >
  <DesktopTitlebar
    v-if="desktopChrome"
    :title="productName"
    :home-available="enabled && !startupError && !draining"
    @home="followSidebar('/workbench')"
  />
  <main v-if="!ready || startupError" class="startup">
    <img
      v-if="!desktopChrome"
      class="brand-symbol"
      src="/brand.png"
      width="36"
      height="36"
      alt=""
    />
    <h1>{{ startupError ? "无法连接工作空间" : "正在连接工作空间" }}</h1>
    <p>{{ startupError || "正在读取核心服务与登录状态…" }}</p>
    <button v-if="startupError" class="primary" @click="connect">
      重新连接
    </button>
  </main>
  <main v-else-if="!authenticated" class="login-shell">
    <section v-if="!desktopChrome" class="login-intro">
      <img
        class="brand-symbol"
        src="/brand.png"
        width="36"
        height="36"
        alt=""
      />
      <h1>{{ productName }}</h1>
      <p class="muted small">媒体整理工作台 · {{ version }}</p>
    </section>
    <form class="login-form" @submit.prevent="login">
      <img
        v-if="!desktopChrome"
        class="brand-symbol"
        src="/brand.png"
        width="40"
        height="40"
        :alt="productName"
      />
      <h2>{{ initialized ? "登录工作台" : "建立你的工作台" }}</h2>
      <p
        v-if="restoreNotice"
        class="restore-notice feedback"
        :class="{ error: restoreNotice.failed }"
        role="status"
      >
        {{ restoreNotice.message }}
      </p>
      <p v-if="!initialized || !hasPassword" class="muted">
        {{
          initialized
            ? "此工作台未设置密码，仅允许从本机免密进入。"
            : desktop
              ? "桌面客户端已验证本机身份，请选择登录方式。"
              : "首次使用时，打开服务端数据目录中的 setup-token 文件，复制其中的初始化令牌。"
        }}
      </p>
      <label v-if="!initialized && !desktop"
        >初始化令牌<input
          v-model="setupToken"
          type="password"
          required
          autocomplete="off"
      /></label>
      <fieldset
        v-if="!initialized && localAvailable"
        class="login-options"
        aria-label="本机登录选项"
      >
        <label class="checkbox-label">
          <input type="checkbox" v-model="skipPassword" />
          <span>不设置管理员密码</span>
        </label>
        <label class="checkbox-label" :class="{ muted: skipPassword }">
          <input
            type="checkbox"
            v-model="allowLocal"
            :disabled="skipPassword"
            aria-describedby="local-access-note"
          />
          <span>允许本机免密访问</span>
        </label>
        <p id="local-access-note" class="muted">
          开启免密后，这台设备上的其他用户也能进入工作台。可在「设置 →
          登录与访问」中更改。
        </p>
      </fieldset>
      <div
        v-if="initialized ? hasPassword : !skipPassword"
        class="login-password"
      >
        <label for="login-password">管理员密码</label>
        <input
          id="login-password"
          v-model="password"
          :type="showPassword ? 'text' : 'password'"
          required
          :autocomplete="initialized ? 'current-password' : 'new-password'"
        />
        <button
          type="button"
          class="icon-button"
          :aria-label="showPassword ? '隐藏密码' : '显示密码'"
          @click="showPassword = !showPassword"
        >
          <AppIcon :name="showPassword ? 'eye-off' : 'eye'" />
        </button>
      </div>
      <p v-if="loginError" class="feedback error" role="alert">
        {{ loginError }}
      </p>
      <button
        v-if="initialized && !hasPassword"
        type="button"
        @click="refreshLoginStatus"
      >
        刷新登录状态
      </button>
      <button v-else class="primary" :disabled="loginBusy">
        {{ loginBusy ? "连接中…" : initialized ? "登录" : "初始化并登录" }}
      </button>
    </form>
  </main>
  <div
    v-if="hasEntered"
    v-show="enabled && !startupError"
    :class="[
      'app-shell',
      { 'nav-collapsed': preferences.collapsed, 'mobile-nav-open': menuOpen },
    ]"
    :inert="!enabled || !!startupError || draining"
  >
    <div
      v-if="menuOpen"
      class="nav-shade"
      aria-hidden="true"
      @click="closeMobileMenu"
    />
    <aside
      id="workspace-sidebar"
      ref="sidebar"
      class="sidebar"
      aria-label="工作空间导航"
    >
      <button
        v-if="menuOpen"
        type="button"
        class="icon-button close-nav"
        aria-label="关闭主导航"
        @click="closeMobileMenu"
      >
        <AppIcon name="close" />
      </button>
      <a
        v-if="!desktopChrome"
        class="brand"
        aria-label="片獭工作台"
        href="#/workbench"
        @click.prevent="followSidebar('/workbench')"
      >
        <img
          class="brand-symbol"
          src="/brand.png"
          width="36"
          height="36"
          alt=""
        />
        <span class="nav-copy">片獭<small>OtterTrove</small></span>
      </a>
      <nav aria-label="主导航">
        <template v-for="item in nav" :key="item.id">
          <span
            v-if="item.id === 'workbench' || item.id === 'playground'"
            class="nav-heading nav-copy"
          >
            {{ item.id === "workbench" ? "工作空间" : "工具与管理" }}
          </span>
          <a
            :href="`#/${item.id}`"
            :class="{ active: parentPage === item.id }"
            :aria-current="parentPage === item.id ? 'page' : undefined"
            :aria-label="item.title"
            :title="item.title"
            @click.prevent="followSidebar(`/${item.id}`)"
            ><AppIcon :name="item.id" /><span class="nav-copy">{{
              item.title
            }}</span
            ><span v-if="item.id === 'jobs' && running" class="nav-count">{{
              running
            }}</span></a
          >
        </template>
      </nav>
      <div class="sidebar-bottom">
        <div class="connection" :title="workspace.hint">
          <span
            :class="['status-dot', { paused: connection !== 'connected' }]"
          /><span class="nav-copy">{{ workspace.label }}</span>
        </div>
        <button
          v-if="connection === 'reconnecting'"
          class="text-action reconnect-action"
          aria-label="实时更新暂停，重新读取工作空间数据"
          title="实时更新暂停 · 重新读取"
          @click="cache.invalidateQueries()"
        >
          <AppIcon name="refresh" /><span>实时更新暂停 · 重新读取</span>
        </button>
        <div class="sidebar-actions">
          <SidebarTheme />
          <button
            class="icon-button collapse-nav"
            :title="preferences.collapsed ? '展开侧导航' : '收起侧导航'"
            :aria-label="preferences.collapsed ? '展开侧导航' : '收起侧导航'"
            @click="preferences.collapsed = !preferences.collapsed"
          >
            <AppIcon
              :name="preferences.collapsed ? 'expand' : 'collapse'"
            /></button
          ><button
            v-if="!automatic"
            class="quiet sign-out"
            aria-label="退出登录"
            title="退出登录"
            @click="signOut"
          >
            <AppIcon name="logout" /><span class="nav-copy">退出</span>
          </button>
        </div>
        <small class="nav-copy muted">{{ version }}</small>
      </div>
    </aside>
    <div class="work-area" :inert="menuOpen">
      <header
        class="topbar"
        :class="{ 'settings-topbar': route.page === 'settings' }"
      >
        <button
          class="icon-button mobile-menu"
          ref="menuTrigger"
          aria-controls="workspace-sidebar"
          :aria-label="menuOpen ? '收起主导航' : '展开主导航'"
          :aria-expanded="menuOpen"
          @click="toggleMobileMenu"
        >
          <AppIcon name="menu" />
        </button>
        <nav
          v-if="route.page === 'settings'"
          class="breadcrumbs settings-breadcrumbs"
          aria-label="路径导航"
        >
          <a
            href="#/workbench"
            class="breadcrumb-root"
            @click.prevent="navigate('/workbench')"
            >工作空间</a
          >
          <span class="breadcrumb-root" aria-hidden="true">/</span>
          <a href="#/settings" @click.prevent="navigate('/settings')">设置</a>
          <span aria-hidden="true">/</span>
          <span class="breadcrumb-current" aria-current="page">{{
            settingsTitle
          }}</span>
        </nav>
        <nav
          v-else
          class="breadcrumbs settings-breadcrumbs"
          aria-label="路径导航"
        >
          <a
            class="breadcrumb-root"
            href="#/workbench"
            @click.prevent="navigate('/workbench')"
            >工作空间</a
          >
          <AppIcon class="breadcrumb-root" name="chevron-right" />
          <span class="breadcrumb-current" aria-current="page">{{
            pageTitle
          }}</span>
        </nav>
        <WorkspaceSearch v-if="authenticated && !draining" /><button
          class="quiet queue-indicator"
          @click="
            navigate(
              summary.data.value?.job_counts?.running
                ? '/jobs?status=running'
                : '/jobs',
            )
          "
        >
          <span
            :class="[
              'status-dot',
              { working: running, paused: connection !== 'connected' },
            ]"
          />{{
            running === undefined
              ? "读取任务状态…"
              : running
                ? `${running} 个进行中任务`
                : "队列空闲"
          }}
          <progress
            v-if="running"
            aria-label="后台任务进度"
            :value="currentProgress?.value"
            :max="currentProgress?.max"
          />
        </button>
      </header>
      <main id="main" ref="main" tabindex="-1" :data-page="route.page">
        <div
          v-for="[key, transfer] in transfers"
          :key="key"
          class="client-transfer"
        >
          {{ transfer.title }}
          <template v-if="transfer.received != null">
            · {{ bytes(transfer.received) }}
            <template v-if="transfer.size">
              / {{ bytes(transfer.size) }}</template
            >
            <template
              v-if="
                transfer.rate != null && transfer.received !== transfer.size
              "
            >
              · {{ bytes(transfer.rate) }}/秒</template
            >
          </template>
          <progress
            :aria-label="transfer.title"
            :max="transfer.size"
            :value="transfer.size ? transfer.received : undefined"
          />
        </div>
        <MediaBatch ref="mediaBatch" />
        <PlanApproval ref="preview" />
        <KeepAlive>
          <PlaygroundView v-if="route.page === 'playground'" />
        </KeepAlive>
        <WorkbenchView v-if="route.page === 'workbench'" :desktop="desktop" />
        <MediaView v-else-if="route.page === 'media'" />
        <LibraryView
          v-else-if="route.page === 'library'"
          :id="route.id"
          @dirty="dirty = $event"
        />
        <ReviewPane
          v-else-if="route.page === 'review'"
          ref="editor"
          :id="route.id"
          :section="route.section"
          @dirty="dirty = $event"
        />
        <PlanView v-else-if="route.page === 'plan'" :id="route.id" />
        <JobsView v-else-if="route.page === 'jobs'" :id="route.id" />
        <SourcesView v-else-if="route.page === 'sources'" />
        <SettingsPane
          v-else-if="route.page === 'settings'"
          ref="editor"
          :section="route.section"
          :desktop="desktop"
          :version="version"
          :local="localAvailable && pickerAvailable"
          @dirty="dirty = $event"
          @restore-finished="restoreFinished"
        />
        <section v-else-if="route.page === 'missing'" class="empty-state">
          <h1>找不到这个页面</h1>
          <button class="primary" @click="navigate('/workbench')">
            返回工作台
          </button>
        </section>
      </main>
    </div>
  </div>
  <progress v-if="slowRequests" class="wait-bar" aria-label="正在等待响应" />
  <ToastHost :covered="menuOpen" />
  <dialog
    ref="leaveDialog"
    class="confirm-dialog"
    aria-labelledby="leave-title"
    @cancel.prevent="finishLeave(false)"
  >
    <progress v-if="savingBeforeLeave" aria-label="正在保存" />
    <h2 id="leave-title">修改尚未保存</h2>
    <p v-if="leaveSaveError" class="feedback error" role="alert">
      {{ leaveSaveError }}
    </p>
    <div class="dialog-actions">
      <button :disabled="savingBeforeLeave" @click="finishLeave(false)">
        继续编辑</button
      ><button
        class="danger"
        :disabled="savingBeforeLeave"
        @click="discardAndLeave"
      >
        放弃修改</button
      ><button
        class="primary"
        :disabled="savingBeforeLeave"
        v-if="route.page !== 'library'"
        @click="saveAndLeave"
      >
        {{ savingBeforeLeave ? "保存中…" : "保存后离开" }}
      </button>
    </div>
  </dialog>
  <div v-if="draining" class="draining" role="status">
    <h2>正在停止核心服务</h2>
    <progress aria-label="正在停止核心服务" />
    <p>等待当前操作到达安全边界，请勿重复关闭。</p>
  </div>
</template>

<style scoped>
.queue-indicator {
  position: relative;
}
.queue-indicator progress,
.wait-bar {
  position: absolute;
  left: 0;
  bottom: 0;
  height: 0.45rem;
  width: 100%;
  accent-color: var(--primary);
  pointer-events: none;
}
.wait-bar {
  position: fixed;
  z-index: 1000;
  top: var(--desktop-titlebar-h, 0px);
  bottom: auto;
}

.client-transfer {
  margin-bottom: var(--space-4);
  font-size: var(--text-sm);
}
.client-transfer progress {
  display: block;
  width: 100%;
  accent-color: var(--primary);
}
.restore-notice {
  overflow-wrap: anywhere;
}
</style>
