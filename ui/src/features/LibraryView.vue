<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from "vue";
import { useQuery, useQueryClient } from "@tanstack/vue-query";
import {
  ApiError,
  request,
  submit,
  text,
  type LibraryMovie,
  type JobRequest,
  type MediaLibrary,
  type MovieDetail,
  type Page,
  type VideoInfo,
} from "../api";
import { useSessionEnabled } from "../session";
import { usePreferences } from "../preferences";
import { useToast } from "../toast";
import { desktopScrollArea, locationState, navigate } from "../navigation";
import { newIntentKey } from "../intent";
import AppIcon from "../components/AppIcon.vue";
import SearchField from "../components/SearchField.vue";
import AppSelect from "../components/AppSelect.vue";
import LibraryFilterInput from "./LibraryFilterInput.vue";
import { filterFields } from "./libraryFilterFields";
import LibraryPoster from "./LibraryPoster.vue";
import NfoBatch from "./NfoBatch.vue";
import NfoEditor from "./NfoEditor.vue";
import PosterBlurControl from "./PosterBlurControl.vue";

const emit=defineEmits<{dirty:[value:boolean]}>();
const props = defineProps<{ id: string }>();
const sessionEnabled = useSessionEnabled();
const cache = useQueryClient();
const toast = useToast();
const preferences = usePreferences();
const library = computed(() => locationState.value.params.get("library") ?? "");
const term = computed(() => locationState.value.params.get("q") ?? "");
const filterExpr = computed(() => locationState.value.params.get("filter_expr") ?? "");
const page = computed(() =>
  Math.max(
    0,
    Number.parseInt(locationState.value.params.get("page") ?? "0") || 0,
  ),
);
const pageSize = 36;
const search = ref(term.value);
const showHelp = ref(false);
const filterOpen = ref(!!filterExpr.value);
const filterDraft = ref(filterExpr.value);
const quickFilterPending = ref(false);
const filterInput = ref<InstanceType<typeof LibraryFilterInput>>();
const filterPending = ref(false);
const filterError = ref("");
let filterRequest: AbortController | undefined;
type RescrapeRequest = Extract<JobRequest, { kind: "rescrape_library" }>;
const selecting = ref(false);
const selectionIds = ref<string[]>([]);
const allMatches = ref(false);
const batch=ref<InstanceType<typeof NfoBatch>>();
const editor=ref<InstanceType<typeof NfoEditor>>();
const rescrapeDialog = ref<HTMLDialogElement>();
const rescrapeSelection = ref<RescrapeRequest["selection"]>();
const rescrapeCount = ref(0);
const rescrapeTitle = ref("");
const rescrapeMode = ref<RescrapeRequest["mode"]>();
const rescrapeBusy = ref(false);
const rescrapeError = ref("");
let rescrapeIntent: { payload: string; key: string } | undefined;
const to = (p: URLSearchParams) => "/library" + (p.size ? "?" + p : "");
const listUrl = computed(() => to(locationState.value.params));
const refs = ref<{ path: string; top: number; id: string }>();
const intentKeys = new Map<string, string>();
let timer: ReturnType<typeof setTimeout> | undefined;

const libraries = useQuery({
  enabled: sessionEnabled,
  queryKey: ["media-libraries"],
  queryFn: () => request<MediaLibrary[]>("/media-libraries"),
});
function moviePageQuery(libraryId: string, keyword: string, expression: string, index: number) {
  return {
    queryKey: ["library-movies", libraryId, keyword, expression, index],
    queryFn: ({ signal }: { signal: AbortSignal }) => {
      const params = new URLSearchParams({
        library_id: libraryId,
        q: keyword,
        offset: String(index * pageSize),
        limit: String(pageSize),
      });
      if (expression) params.set("filter_expr", expression);
      return request<Page<LibraryMovie>>("/library-movies?" + params, { signal });
    },
  };
}
const list = useQuery(computed(() => ({
  ...moviePageQuery(library.value, term.value, filterExpr.value, page.value),
  enabled: sessionEnabled.value && !props.id,
  retry: (attempts: number, error: Error) =>
    attempts < 1 && !(error instanceof ApiError && error.status === 400),
})));
function isExpressionError(error: unknown): error is ApiError {
  return error instanceof ApiError && error.status === 400 && error.message.startsWith("筛选表达式");
}
const linkedFilterError = computed(() =>
  isExpressionError(list.error.value) ? list.error.value.message : "",
);
const filterFeedback = computed(() =>
  filterError.value || (filterDraft.value === filterExpr.value ? linkedFilterError.value : ""),
);
watch(linkedFilterError, (error) => {
  if (error) filterOpen.value = true;
});
const selectedCount = computed(() =>
  allMatches.value
    ? Math.max(0, (list.data.value?.total ?? 0) - selectionIds.value.length)
    : selectionIds.value.length,
);
const isSelected = (id: string) =>
  allMatches.value !== selectionIds.value.includes(id);
function toggleMovie(id: string) {
  selectionIds.value = selectionIds.value.includes(id)
    ? selectionIds.value.filter((item) => item !== id)
    : [...selectionIds.value, id];
}
function clearSelection() {
  selectionIds.value = [];
  allMatches.value = false;
}
watch([library, term, filterExpr], clearSelection);
function openRescrape(movie?: LibraryMovie, nfoOnly=false) {
  if(rescrapeBusy.value) return;
  const count = movie ? 1 : selectedCount.value;
  if (!count) return;
  rescrapeCount.value = count;
  rescrapeTitle.value = movie?.title ?? "";
  if(nfoOnly)rescrapeMode.value="nfo";
  rescrapeSelection.value = selectedMovies(movie)
  rescrapeError.value = "";
  rescrapeDialog.value?.showModal();
}
function selectedMovies(movie?:LibraryMovie):RescrapeRequest["selection"]{
  return allMatches.value && !movie
    ? {
        type: "filter",
        library_id: library.value || null,
        q: term.value,
        ...(filterExpr.value ? { filter_expr: filterExpr.value } : {}),
        count: list.data.value!.total,
        excluded_movie_ids: [...selectionIds.value],
      }
    : { type: "movies", movie_ids: movie ? [movie.id] : [...selectionIds.value] };
}
async function rescrape() {
  if (!rescrapeSelection.value || !rescrapeMode.value || rescrapeBusy.value) return;
  const body: RescrapeRequest = {
    kind: "rescrape_library",
    selection: rescrapeSelection.value,
    mode: rescrapeMode.value,
  };
  const payload = JSON.stringify(body);
  if (rescrapeIntent?.payload !== payload)
    rescrapeIntent = { payload, key: newIntentKey() };
  rescrapeBusy.value = true;
  rescrapeError.value = "";
  try {
    const { job_id } = await submit(body, rescrapeIntent.key);
    rescrapeIntent = undefined;
    rescrapeMode.value = undefined;
    const foreground = rescrapeDialog.value?.open;
    if(foreground) {
      clearSelection();
      selecting.value = false;
      rescrapeDialog.value?.close();
    }
    toast.info(`已提交 ${rescrapeCount.value} 部影片的重新刮削任务。`);
    void cache.invalidateQueries({ queryKey: ["jobs"] });
    if(foreground) await navigate(`/jobs/${encodeURIComponent(job_id)}?kind=rescrape_library`);
  } catch (error) {
    rescrapeError.value = error instanceof Error ? error.message : String(error);
    if(!rescrapeDialog.value?.open) toast.failed("提交重新刮削", error);
    void list.refetch();
  } finally {
    rescrapeBusy.value = false;
  }
}
const detail = useQuery({
  enabled: computed(() => sessionEnabled.value && !!props.id),
  queryKey: computed(() => ["library-movie", props.id]),
  queryFn: ({ signal }) =>
    request<MovieDetail>(`/library-movies/${props.id}`, { signal }),
});
const videos = ref<
  Record<
    number,
    { state: "pending" | "failed" | "ready"; info?: VideoInfo; error?: string }
  >
>({});
const videoDone=computed(()=>Object.values(videos.value).filter(v=>v.state!=="pending").length);
let videoAbort: AbortController;
async function loadVideo(i: number) {
  const id = props.id;
  const signal = videoAbort.signal;
  videos.value[i] = { state: "pending" };
  try {
    const info = await request<VideoInfo>(`/library-movies/${id}/videos/${i}`, {
      signal,
    });
    if (!signal.aborted) videos.value[i] = { state: "ready", info };
  } catch (cause) {
    if (!signal.aborted)
      videos.value[i] = {
        state: "failed",
        error: cause instanceof Error ? cause.message : String(cause),
      };
  }
}
watch(
  () => props.id,
  () => {
    videoAbort?.abort();
    videoAbort = new AbortController();
    videos.value = {};
  },
  { immediate: true },
);
watch(
  () => detail.data.value,
  (movie) => {
    if (!movie || movie.id !== props.id) return;
    // Read video headers on the detail screen with limited parallelism.
    const signal = videoAbort.signal;
    const indexes = movie.files
      .map((_, i) => i)
      .filter((i) => !videos.value[i]);
    for (const index of indexes) videos.value[index] = { state: "pending" };
    const drain = async () => {
      while (!signal.aborted && indexes.length)
        await loadVideo(indexes.shift()!);
    };
    void drain();
    void drain();
  },
  { immediate: true },
);

const shownLibraries = computed(() =>
  (libraries.data.value ?? []).filter(
    (l) => !library.value || l.id === library.value,
  ),
);
const offline = computed(() =>
  shownLibraries.value.filter((l) => l.index_error),
);
const busy = ref(false);
const failure = ref("");
const refreshDone=ref(0), refreshTotal=ref(0);
async function refresh() {
  busy.value = true;
  failure.value = "";
  const targets = [...shownLibraries.value];
  refreshDone.value=0;
  refreshTotal.value=targets.length;
  const outcomes = await Promise.allSettled(
    targets.map(async ({ id }) => {
      const key = intentKeys.get(id) ?? newIntentKey();
      intentKeys.set(id, key);
      const job = await submit(
        { kind: "index_library", media_library_id: id },
        key,
      );
      intentKeys.delete(id);
      return job.job_id;
    }).map(result=>result.finally(()=>refreshDone.value++)),
  );
  const failed = targets
    .filter((_, i) => outcomes[i].status === "rejected")
    .map((l) => l.name);
  if (failed.length) failure.value = "未能提交刷新：" + failed.join("、");
  const count = targets.length - failed.length;
  if (count) {
    toast.info(`已提交 ${count} 个媒体库的刷新任务。`);
    void cache.invalidateQueries({ queryKey: ["jobs"] });
  }
  busy.value = false;
}
function filter(changes: Record<string, string | number>, replace = false) {
  const params = new URLSearchParams(locationState.value.params);
  if (!("page" in changes)) params.delete("page");
  for (const [k, v] of Object.entries(changes))
    v ? params.set(k, String(v)) : params.delete(k);
  return navigate(to(params), replace);
}
watch(filterExpr, (expression) => {
  filterInput.value?.resetQuick();
  filterDraft.value = expression;
  filterError.value = "";
  if (expression) filterOpen.value = true;
});
watch(() => props.id, () => { quickFilterPending.value = false; });
watch(filterDraft, () => {
  filterError.value = "";
  filterRequest?.abort();
});
watch(search, () => filterRequest?.abort());
watch(locationState, () => filterRequest?.abort());

function restoreFilter() {
  filterInput.value?.resetQuick();
  filterDraft.value = filterExpr.value;
  filterError.value = "";
  filterRequest?.abort();
  void nextTick(() => filterInput.value?.focus());
}

async function toggleFilter() {
  filterOpen.value = !filterOpen.value;
  if (filterOpen.value) {
    await nextTick();
    filterInput.value?.focus();
  }
}

async function applyAdvancedFilter() {
  const expression = filterDraft.value;
  if (
    quickFilterPending.value ||
    expression === filterExpr.value ||
    filterPending.value ||
    search.value.trim() !== term.value
  ) return;
  if (!expression.trim()) {
    if (filterExpr.value) await filter({ filter_expr: "" });
    return;
  }
  if (Array.from(expression).length > 512) {
    filterError.value = "筛选表达式第 513 个字符：表达式最多 512 个字符";
    void filterInput.value?.focusExpression();
    return;
  }

  const controller = new AbortController();
  const { signal } = controller;
  filterRequest = controller;
  filterPending.value = true;
  filterError.value = "";
  const source = locationState.value;
  const query = moviePageQuery(library.value, term.value, expression, 0);
  try {
    const result = await query.queryFn({ signal });
    if (
      signal.aborted ||
      locationState.value !== source ||
      filterDraft.value !== expression ||
      search.value.trim() !== term.value
    ) return;
    cache.setQueryData(query.queryKey, result);
    await filter({ filter_expr: expression });
  } catch (error) {
    if (signal.aborted) return;
    filterError.value = error instanceof Error ? error.message : String(error);
    if (isExpressionError(error)) void filterInput.value?.focusExpression();
  } finally {
    filterPending.value = false;
    filterRequest = undefined;
  }
}

function clearAdvancedFilter() {
  filterInput.value?.resetQuick();
  filterDraft.value = "";
  filterError.value = "";
  filterRequest?.abort();
  if (filterExpr.value) void filter({ filter_expr: "" });
}
watch(term, (v) => {
  search.value = v;
});
watch(search, (v) => {
  clearTimeout(timer);
  timer = setTimeout(() => {
    if (!props.id && v.trim() !== term.value) filter({ q: v.trim() }, true);
  }, 250);
});
async function open(id: string) {
  refs.value = {
    path: listUrl.value,
    top: desktopScrollArea()?.scrollTop ?? window.scrollY,
    id,
  };
  const params = locationState.value.params;
  await navigate(`/library/${id}${params.size ? "?" + params : ""}`);
}
watch(
  [() => props.id, () => list.data.value],
  async ([id, data]) => {
    if (id || !data || refs.value?.path !== listUrl.value) return;
    const saved = refs.value;
    refs.value = undefined;
    await nextTick();
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        if (props.id || saved.path !== listUrl.value) return;
        document
          .getElementById(`movie-${saved.id}`)
          ?.focus({ preventScroll: true });
        (desktopScrollArea() ?? window).scrollTo({ top: saved.top });
      }),
    );
  },
  { flush: "post" },
);
watch([() => list.data.value?.total, page], ([total, current]) => {
  if (
    !props.id &&
    total !== undefined &&
    current > Math.max(0, Math.ceil(total / pageSize) - 1)
  ) {
    filter({ page: Math.max(0, Math.ceil(total / pageSize) - 1) }, true);
  }
});
onUnmounted(() => {
  clearTimeout(timer);
  filterRequest?.abort();
  videoAbort?.abort();
});

const information = [
  ["ori_title", "原标题"],
  ["publish_date", "发行日期"],
  ["score", "评分"],
  ["actress", "演员"],
  ["director", "导演"],
  ["serial", "系列"],
  ["producer", "片商"],
  ["publisher", "发行商"],
  ["genre", "类别"],
  ["output_tags", "标签"],
] as const;
const size = (bytes: number) =>
  bytes < 2 ** 20
    ? `${(bytes / 1024).toFixed(1)} KiB`
    : `${(bytes / 2 ** 20).toFixed(1)} MiB`;
function videoText(info: VideoInfo) {
  return [
    info.duration_ms
      ? `${Math.floor(info.duration_ms / 60000)} 分 ${Math.floor(info.duration_ms / 1000) % 60} 秒`
      : "",
    info.width && info.height ? `${info.width} × ${info.height}` : "",
    info.video_codec,
    info.audio_codecs.join(" / "),
  ]
    .filter(Boolean)
    .join(" · ");
}
</script>

<template>
  <section v-if="!id" class="collection">
    <div class="page-heading">
      <div>
        <h1>媒体库</h1>
        <p v-if="list.data.value">{{ list.data.value.total }} 部影片</p>
      </div>
      <div class="heading-actions">
        <button
          v-if="list.data.value?.items.length || selecting"
          :aria-pressed="selecting"
          @click="selecting = !selecting; clearSelection()"
        >{{ selecting ? "退出批量选择" : "批量选择" }}</button>
        <button v-if="!selecting && libraries.data.value?.length" @click="batch?.open()">应用字段映射</button>
        <button
          v-if="libraries.data.value?.length"
          :disabled="busy || !shownLibraries.length"
          @click="refresh"
        >
          <AppIcon name="refresh" />刷新{{ library ? "媒体库" : "全部媒体库" }}
        </button>
        <button @click="navigate('/settings/libraries')">管理媒体库</button>
      </div>
    </div>
    <div v-if="selecting" class="rescrape-selection" aria-label="影片选择">
      <span aria-live="polite">已选 {{ selectedCount }} 部影片</span>
      <button
        type="button"
        :disabled="!list.data.value?.total || list.isFetching.value || filterPending || search.trim() !== term || (allMatches && !selectionIds.length)"
        @click="clearSelection(); allMatches = true"
      >全选当前筛选结果</button>
      <button type="button" :disabled="!selectedCount" @click="clearSelection">清空选择</button>
      <button
        type="button"
        class="primary"
        :disabled="!selectedCount || filterPending || search.trim() !== term || (allMatches && list.isFetching.value)"
        @click="openRescrape()"
      >重新刮削</button>
      <button :disabled="!selectedCount || filterPending || search.trim() !== term || (allMatches && list.isFetching.value)" @click="batch?.open(selectedMovies(),selectedCount)">应用字段映射</button>
    </div>
    <div class="browse-tools">
      <div class="library-toolbar collection-filters">
        <label v-if="libraries.data.value?.length" class="inline-label"
          >媒体库<AppSelect
            :model-value="library"
            label="媒体库"
            :options="[
              { value: '', label: '全部媒体库' },
              ...libraries.data.value.map((l) => ({
                value: l.id,
                label: l.name,
              })),
            ]"
            @update:model-value="filter({ library: String($event) })"
        /></label>
        <PosterBlurControl v-model="preferences.posterBlur" />
        <SearchField v-if="libraries.data.value?.length" v-model="search" label="搜索影片" placeholder="搜索片名或番号" :maxlength="150" />
        <button
          type="button"
          class="filter-toggle"
          aria-controls="library-filter-editor"
          :aria-label="filterExpr ? '高级筛选（已启用）' : '高级筛选'"
          :class="{ active: filterExpr }"
          :aria-expanded="filterOpen"
          @click="toggleFilter"
        >
          <AppIcon name="filter" />高级筛选
          <span v-if="filterExpr" class="active-filter">已启用</span>
          <AppIcon name="chevron-down" />
        </button>
      </div>
    </div>
    <form
      v-show="filterOpen"
      id="library-filter-editor"
      class="library-filter-editor"
      @submit.prevent="applyAdvancedFilter"
    >
      <LibraryFilterInput
        id="library-filter-input"
        ref="filterInput"
        v-model="filterDraft"
        v-model:pending="quickFilterPending"
        :library-id="library"
        :applied="filterExpr"
        :invalid="filterFeedback.startsWith('筛选表达式')"
        :described-by="filterFeedback ? 'library-filter-error' : undefined"
      />
      <p v-if="filterFeedback" id="library-filter-error" class="feedback error" role="alert">
        {{ filterFeedback }}
      </p>
      <div class="filter-footer">
        <button
          type="button"
          class="text-action"
          aria-controls="filter-reference"
          :aria-expanded="showHelp"
          @click="showHelp = !showHelp"
        ><AppIcon name="help" />语法帮助</button>
        <div class="filter-actions">
          <button
            v-if="filterExpr && (filterDraft !== filterExpr || quickFilterPending)"
            type="button"
            class="text-action"
            @click="restoreFilter"
          >撤销修改</button>
          <button type="button" class="quiet" :disabled="!filterExpr && !filterDraft && !quickFilterPending" @click="clearAdvancedFilter">
            清除筛选
          </button>
          <button
            type="submit"
            class="primary"
            :disabled="filterPending || quickFilterPending || (!filterDraft.trim() && !filterExpr) || filterDraft === filterExpr || search.trim() !== term"
          >{{ filterPending ? "正在应用…" : "应用筛选" }}</button>
        </div>
      </div>
      <div v-show="showHelp" id="filter-reference" class="library-filter-help">
        <div>
          <h3>组合条件</h3>
          <p><code>年份:2025 且 (类型:剧情 或 类型:喜剧)</code></p>
          <p>先算「非」，再算「且」，最后算「或」。可用括号分组，也支持 NOT、AND、OR。逻辑词与相邻文字用空格隔开。</p>
          <p>点击条件修改，点击「且」「或」切换。用「选择条件」选中连续条件后可加括号或取反。点击括号外框可选中整组。</p>
          <p>拖动或按 Alt + 左右方向键调整顺序。用上下方向键选取候选值，按 Enter 确认。</p>
        </div>
        <div>
          <h3>匹配方式</h3>
          <p><code>:</code> 或 <code>=</code> 完全匹配，<code>~</code> 查找包含的文字。含空格或运算符的值用双引号包裹。</p>
          <p><code>评分>=8 且 时长&lt;=120</code> 查找评分至少为 8、时长不超过 120 分钟的影片。</p>
          <p>年份、发行日期也能比较大小。日期可精确到年、月或日，如 <code>发行日期>=2020-05</code>。</p>
          <p><code>演员:?</code> 匹配有演员资料的影片。<code>非 演员:甲</code> 也会匹配缺少演员资料的影片。</p>
        </div>
        <div>
          <h3>字段别名</h3>
          <dl class="library-filter-fields">
            <template v-for="{ label, alias, extraLabel } in filterFields" :key="alias">
              <dt>{{ label }}{{ extraLabel ? " / " + extraLabel : "" }}</dt>
              <dd><code>{{ alias }}</code></dd>
            </template>
          </dl>
        </div>
      </div>
    </form>
    <progress v-if="busy" aria-label="提交媒体库刷新" :max="refreshTotal" :value="refreshDone"/>
    <p v-if="failure" class="feedback error" role="alert">
      {{ failure }} <button :disabled="busy" @click="refresh">重试</button>
    </p>
    <p
      v-if="libraries.error.value || (list.error.value && !linkedFilterError)"
      class="feedback error"
      role="alert"
    >
      {{ libraries.error.value?.message || list.error.value?.message }}
      <button
        @click="
          libraries.refetch();
          list.refetch();
        "
      >
        重试读取
      </button>
    </p>
    <p v-for="lib in offline" :key="lib.id" class="feedback warning">
      「{{ lib.name }}」刷新失败，保留上次索引。{{ lib.index_error }}
    </p>
    <div
      v-if="list.isPending.value || libraries.isPending.value"
      class="skeleton-list"
      aria-label="正在读取影片"
    >
      <div v-for="n in 5" :key="n" />
    </div>
    <div
      v-else-if="!list.data.value?.items.length && !list.error.value"
      class="empty-state"
    >
      <AppIcon name="media" />
      <h2>{{ term || filterExpr ? "没有匹配的影片" : "尚无收录影片" }}</h2>
      <template v-if="term || filterExpr">
        <div v-if="term || !filterOpen" class="library-empty-actions">
          <button v-if="term" type="button" @click="filter({ q: '' })">清除搜索</button>
          <button v-if="filterExpr && !filterOpen" type="button" @click="clearAdvancedFilter">清除筛选</button>
        </div>
      </template>
      <button
        v-else-if="!libraries.data.value?.length"
        class="primary"
        @click="navigate('/settings/libraries')"
      >
        添加媒体库
      </button>
      <a
        v-else
        href="#/jobs?kind=index_library"
        @click.prevent="navigate('/jobs?kind=index_library')"
        >查看索引任务</a
      >
    </div>
    <ul v-else class="poster-grid">
      <li v-for="movie in list.data.value?.items" :key="movie.id">
        <a
          :id="`movie-${movie.id}`"
          :href="`#/library/${movie.id}${locationState.params.size ? '?' + locationState.params : ''}`"
          @click.prevent="open(movie.id)"
        >
          <LibraryPoster
            :id="movie.id"
            :available="movie.has_poster"
            :revision="movie.poster_revision"
            :age-restricted="movie.age_restricted"
          />
          <strong :title="movie.title">{{ movie.title }}</strong>
          <span class="muted" :title="library ? undefined : movie.library_name">{{
            [
              movie.identifier,
              movie.year,
              movie.video_count > 1 ? movie.video_count + " 个分盘" : "",
              library ? "" : movie.library_name,
            ]
              .filter(Boolean)
              .join(" · ")
          }}</span>
        </a>
        <label
          v-if="selecting"
          class="rescrape-check"
          :class="{ selected: isSelected(movie.id) }"
        >
          <input
            type="checkbox"
            :checked="isSelected(movie.id)"
            :aria-label="`选择 ${movie.title}`"
            @change="toggleMovie(movie.id)"
          />
        </label>
      </li>
    </ul>
    <nav
      v-if="(list.data.value?.total ?? 0) > pageSize"
      class="heading-actions collection-pagination"
      aria-label="影片分页"
    >
      <button :disabled="page === 0" @click="filter({ page: page - 1 })">
        上一页
      </button>
      <span
        >{{ page + 1 }} /
        {{ Math.ceil(list.data.value!.total / pageSize) }}</span
      >
      <button
        :disabled="(page + 1) * pageSize >= list.data.value!.total"
        @click="filter({ page: page + 1 })"
      >
        下一页
      </button>
    </nav>
  </section>
  <section v-else class="collection">
    <div class="library-toolbar">
      <a
        :href="'#' + listUrl"
        class="text-action"
        @click.prevent="navigate(listUrl)"
        >返回媒体库</a
      >
      <PosterBlurControl v-model="preferences.posterBlur" />
    </div>
    <div
      v-if="detail.isPending.value"
      class="skeleton-list"
      aria-label="正在读取影片"
    >
      <div v-for="n in 5" :key="n" />
    </div>
    <p v-else-if="detail.error.value" class="feedback error" role="alert">
      {{ detail.error.value.message }}
      <button @click="detail.refetch()">重试</button>
    </p>
    <template v-else-if="detail.data.value">
      <div class="collection-detail">
        <LibraryPoster
          :id="id"
          :available="detail.data.value.has_poster"
          :revision="detail.data.value.poster_revision"
          :age-restricted="detail.data.value.age_restricted"
          eager
        />
        <div>
          <div class="page-heading">
            <div>
              <h1>{{ detail.data.value.title }}</h1>
              <p>
                {{
                  [detail.data.value.identifier, detail.data.value.library_name]
                    .filter(Boolean)
                    .join(" · ")
                }}
              </p>
            </div>
            <div class="heading-actions">
            <button v-if="detail.data.value.nfo" type="button" @click="editor?.open()">编辑 NFO</button>
            <button type="button" @click="openRescrape(detail.data.value,!detail.data.value.nfo)">{{detail.data.value.nfo?'重新刮削':'重新刮削 NFO'}}</button>
            </div>
          </div>
          <p v-if="detail.data.value.index_error" class="feedback warning">
            媒体库索引曾刷新失败，部分文件可能不可访问。
          </p>
          <p
            v-if="text(detail.data.value.metadata.plot)"
            class="collection-plot"
          >
            {{ text(detail.data.value.metadata.plot) }}
          </p>
          <dl class="summary-list">
            <template v-for="[key, label] in information" :key="key">
              <template v-if="text(detail.data.value.metadata[key])"
                ><dt>{{ label }}</dt>
                <dd>{{ text(detail.data.value.metadata[key]) }}</dd></template
              >
            </template>
          </dl>
        </div>
      </div>
      <h2>视频文件</h2>
      <div v-if="videoDone<detail.data.value.files.length">
        已检查视频参数 {{videoDone}} / {{detail.data.value.files.length}} 个文件
        <progress aria-label="读取视频参数" :max="detail.data.value.files.length" :value="videoDone"/>
      </div>
      <article
        v-for="(file, i) in detail.data.value.files"
        :key="file.path"
        class="library-record video-record"
      >
        <h3>{{ file.name }}</h3>
        <p class="path">{{ file.path }}</p>
        <p class="muted">
          {{
            [
              file.disc ? "第 " + file.disc + " 盘" : "",
              file.format.toUpperCase(),
              size(file.size),
            ]
              .filter(Boolean)
              .join(" · ")
          }}
        </p>
        <p v-if="videos[i]?.state === 'failed'" class="muted">
          视频参数不可用。{{ videos[i].error }}
          <button type="button" @click="loadVideo(i)">重试读取</button>
        </p>
        <p v-else-if="videos[i]?.info">
          {{ videoText(videos[i].info!) || "暂无视频参数" }}
        </p>
        <p v-else class="muted">正在读取视频参数…</p>
      </article>
      <details v-if="detail.data.value.nfo" class="library-record">
        <summary>查看原始 NFO</summary>
        <p v-if="detail.data.value.nfo_error" class="feedback warning">
          {{ detail.data.value.nfo_error }}
        </p>
        <pre>{{ detail.data.value.nfo }}</pre>
      </details>
      <p v-else class="muted">
        {{ detail.data.value.nfo_error || "此影片没有 NFO 文件。" }}
      </p>
    </template>
  </section>
  <NfoEditor v-if="id" :key="id" :id="id" ref="editor" @dirty="emit('dirty',$event)"/>
  <NfoBatch v-else-if="libraries.data.value" ref="batch" :current="library" :libraries="libraries.data.value" :auto="locationState.params.get('map')==='1'"/>
  <dialog ref="rescrapeDialog" class="confirm-dialog"
    aria-labelledby="library-rescrape-title" aria-describedby="library-rescrape-impact"
    >
    <form @submit.prevent="rescrape">
      <h2 id="library-rescrape-title">重新刮削 {{ rescrapeCount }} 部影片</h2>
      <p v-if="rescrapeTitle" class="rescrape-movie">{{ rescrapeTitle }}</p>
      <p id="library-rescrape-impact">
        <template v-if="rescrapeMode !== 'nfo'">选中的海报将被替换。</template>
        <template v-if="rescrapeMode !== 'poster'">NFO 只补空缺。</template>
        缺失的附件会在原目录创建。视频和字幕保留在原位置。
      </p>
      <fieldset class="rescrape-modes" :disabled="rescrapeBusy">
        <legend>更新内容</legend>
        <label><input v-model="rescrapeMode" type="radio" name="rescrape-mode" value="poster" />仅重新获取海报</label>
        <label><input v-model="rescrapeMode" type="radio" name="rescrape-mode" value="nfo" />仅更新 NFO</label>
        <label><input v-model="rescrapeMode" type="radio" name="rescrape-mode" value="both" />更新海报和 NFO</label>
      </fieldset>
      <progress v-if="rescrapeBusy" aria-label="提交重新刮削"/>
      <p v-if="rescrapeError" class="feedback error" role="alert">{{ rescrapeError }}</p>
      <div class="dialog-actions">
        <button type="button" @click="rescrapeDialog?.close()">{{rescrapeBusy?"后台继续提交":"取消"}}</button>
        <button type="submit" class="primary" :disabled="rescrapeBusy || !rescrapeMode">
          {{ rescrapeBusy ? "提交中…" : "提交重新刮削" }}
        </button>
      </div>
    </form>
  </dialog>
</template>

<style scoped>
.filter-toggle .app-icon,
.filter-footer .app-icon {
  width: var(--icon-sm);
  height: var(--icon-sm);
}
.filter-toggle[aria-expanded="true"],
.filter-toggle.active {
  color: var(--foreground-link);
  background: var(--selected);
  border-color: var(--selected-border);
}
.filter-toggle .app-icon:last-child {
  transition: transform var(--duration-fast);
}
.filter-toggle[aria-expanded="true"] .app-icon:last-child {
  transform: rotate(180deg);
}
.active-filter {
  font-size: var(--text-xs);
  font-weight: var(--weight-semibold);
}
.library-filter-editor {
  container: filter / inline-size;
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: var(--space-4);
  min-width: 0;
  margin-block: var(--space-5);
  padding: var(--space-5) var(--space-6) var(--space-4);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: var(--surface);
}
.filter-footer,
.filter-actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--space-3);
}
.filter-footer {
  justify-content: space-between;
}
.filter-actions {
  margin-inline-start: auto;
}
.filter-actions .primary {
  min-width: 7.5rem;
}
.filter-actions .quiet {
  color: var(--muted);
}
.filter-actions .quiet:disabled {
  opacity: .6;
}
.library-filter-help {
  display: grid;
  grid-template-columns: 1fr 1fr minmax(16rem, .8fr);
  gap: var(--space-6);
  padding-block: var(--space-5);
  border-top: 1px solid var(--hairline);
  overflow-wrap: anywhere;
  color: var(--muted);
}
.library-filter-help h3 {
  font-size: var(--text-sm);
  color: var(--text);
  margin: 0;
}
.library-filter-help p {
  margin: var(--space-3) 0 0;
}
.library-filter-help code {
  color: var(--foreground-link);
  font-family: var(--font-mono), var(--font-ui);
}
.library-filter-fields {
  display: grid;
  grid-template-columns: max-content 1fr;
  gap: var(--space-2) var(--space-4);
  margin: var(--space-3) 0 0;
}
.library-filter-fields dd {
  margin: 0;
}
@container filter (max-width: 760px) {
  .library-filter-help {
    grid-template-columns: minmax(0, 1fr);
  }
}
@container filter (max-width: 410px) {
  .filter-footer, .filter-actions {
    gap: var(--space-2);
  }
  .filter-actions .primary {
    min-width: 0;
  }
  .filter-actions button {
    padding-inline: var(--space-3);
  }
}
.library-empty-actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: var(--space-3);
}
.rescrape-selection {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--space-3) var(--space-4);
  margin-block: var(--space-4);
  padding: var(--space-4);
  border-radius: var(--radius-md);
  border: 1px solid var(--selected-border);
  background: var(--selected);
}
.rescrape-check {
  position: absolute;
  inset: 0 auto auto 0;
  z-index: 1;
  display: block;
  width: 100%;
  aspect-ratio: 2 / 3;
  border-radius: 8px;
  border: 2px solid transparent;
  cursor: pointer;
}
.rescrape-check.selected {
  border-color: var(--primary);
  background: color-mix(in srgb, var(--primary) 18%, transparent);
}
.rescrape-check input {
  position: absolute;
  top: var(--space-3);
  left: var(--space-3);
  z-index: 1;
  width: 24px;
  height: 24px;
  min-height: 24px;
  margin: 0;
  border-radius: 4px;
  background: var(--surface);
}
.rescrape-modes {
  display: grid;
  gap: 8px;
  min-width: 0;
  margin-block: 12px;
  border: 0;
  padding: 0;
}
.rescrape-modes label {
  display: flex;
  flex-direction: row;
  align-items: center;
  gap: 8px;
  min-height: var(--control-h);
  cursor: pointer;
}
.rescrape-modes input {
  width: var(--icon-sm);
  min-height: var(--icon-sm);
  height: var(--icon-sm);
  accent-color: var(--primary);
  padding: 0;
}
.rescrape-movie {
  overflow-wrap: anywhere;
}
.poster-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 145px), 1fr));
  gap: var(--space-6) var(--space-5);
  padding: 0;
  list-style: none;
}
.poster-grid > li {
  position: relative;
  min-width: 0;
}
.poster-grid a {
  display: grid;
  gap: var(--space-2);
  color: inherit;
  text-decoration: none;
}
.poster-grid a:focus-visible {
  border-radius: var(--radius-sm);
}
.poster-grid a:is(:hover, :focus-visible) .library-poster {
  border-color: var(--selected-border);
  box-shadow: 0 0 0 2px var(--selected);
}
.poster-grid a:hover strong {
  text-decoration: underline;
}
.poster-grid strong,
.poster-grid .muted {
  display: -webkit-box;
  -webkit-box-orient: vertical;
  -webkit-line-clamp: 2;
  overflow: hidden;
  overflow-wrap: anywhere;
}
.poster-grid .muted {
  font-size: var(--text-xs);
}
.collection-pagination {
  justify-content: center;
}
.collection-detail {
  display: grid;
  grid-template-columns: minmax(110px, 210px) minmax(0, 1fr);
  gap: var(--space-5);
  align-items: start;
  margin: var(--space-4) 0;
}
.collection-detail h1,
.collection-detail dd,
.video-record .path,
.video-record h3 {
  overflow-wrap: anywhere;
}
.collection-detail .page-heading {
  display: grid;
  grid-template-columns: minmax(0, 1fr) 7.5rem;
  align-items: start;
}
.collection-detail .page-heading > div {
  min-width: 0;
}
.collection-detail .page-heading > button {
  width: 100%;
}
.collection-plot {
  white-space: pre-line;
  overflow-wrap: anywhere;
}
.collection pre {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
@media (max-width: 540px) {
  .library-filter-editor {
    padding: var(--space-4);
  }
  .collection-filters > .search-field {
    flex: 1 1 10rem;
    min-width: 0;
  }
  .collection-filters > .poster-blur-control {
    flex-basis: 100%;
  }
  .collection-detail {
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-3);
  }
  .collection-detail .page-heading {
    grid-template-columns: minmax(0, 1fr);
  }
  .collection-detail .page-heading > button {
    width: auto;
    justify-self: start;
  }
  .collection-detail > .library-poster {
    width: min(55%, 170px);
  }
}
</style>
