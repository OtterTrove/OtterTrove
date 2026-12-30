<script setup lang="ts">
import PlanDestination from "./PlanDestination.vue";
import AppIcon from "../components/AppIcon.vue";
import type { Destination } from "../api";
import { computed, onBeforeUnmount, ref } from "vue";
import { label, requestResponse, text, type Metadata } from "../api";
import { fieldLabels, modeLabels, operationLabels } from "../domain";
type FileRow = {
  name: string;
  kind: "video" | "subtitle" | "other";
  identifier?: string | null;
  disc?: number | null;
  suffix?: { raw: string; standard: string; genres: string[]; tags: string[] } | null;
};
type OutputPreview = {
  destination?: Destination;
  mode: string;
  targets: { target: string; kind: string }[];
  nfo: string | null;
  warnings: string[];
  conflicts: string[];
};
const fileLabels: Record<string, string> = {
  ...operationLabels,
  video: "视频",
  subtitle: "字幕",
  other: "其他文件",
};
type Evidence = { source: string; status: string; error?: string };
type Preview = {
  id: string;
  phase: string;
  source: string;
  evidence: Evidence[];
  data: Metadata;
  origins: Metadata;
  thumbnail?: string;
  coverUrl?: string;
  artAttempted?: boolean;
  output?: OutputPreview;
};
type Update =
  | { type: "files"; files: FileRow[]; identifiers: string[] }
  | { type: "fetch"; id: string; source: string }
  | ({ type: "source"; id: string } & Evidence)
  | { type: "metadata"; id: string; data: Metadata; origins: Metadata }
  | { type: "output"; id: string; output: OutputPreview }
  | {
      type: "artwork";
      id: string;
      thumbnail: string | null;
      url?: string;
      attempted: boolean;
    }
  | { type: "done" };

const input = ref(""),
  files = ref<FileRow[]>([]),
  previews = ref<Preview[]>([]),
  received = ref(false),
  busy = ref(false),
  error = ref(""),
  stopped = ref(false);
const names = computed(() =>
  input.value
    .split(/\r?\n/)
    .map((s) => s.trim())
    .filter(Boolean),
);
const finished = computed(()=>previews.value.filter(p=>p.phase==="完成").length);
const videos = computed(
  () => files.value.filter((f) => f.kind === "video").length,
);
const example = "ABC-123_中字-CD1.mkv\nABC-123-C-CD2.mp4\nABC-123-C-CD2.zh.srt";
const submittedNames = ref("");
const nameInput = ref<HTMLTextAreaElement>();
function fillExample() {
  if (input.value.trim() || busy.value) return;
  input.value = example;
  error.value = "";
  nameInput.value?.focus();
}
let active: AbortController | undefined;
onBeforeUnmount(() => active?.abort());
function stop() {
  active?.abort();
}
function update(e: Update) {
  if (e.type === "files") {
    files.value = e.files;
    received.value = true;
    previews.value = e.identifiers.map((id) => ({
      id,
      phase: "等待抓取",
      source: "",
      evidence: [],
      data: {},
      origins: {},
    }));
    return;
  }
  if (e.type === "done") return;
  const p = previews.value.find((p) => p.id === e.id);
  if (!p) return;
  if (e.type === "fetch") {
    p.phase = "正在抓取";
    p.source = e.source;
  }
  if (e.type === "source")
    p.evidence.push({ source: e.source, status: e.status, error: e.error });
  if (e.type === "metadata") {
    p.data = e.data;
    p.origins = e.origins;
    p.phase = "生成海报预览";
    p.source = "";
  }
  if (e.type === "output") p.output = e.output;
  if (e.type === "artwork") {
    p.thumbnail = e.thumbnail ?? undefined;
    p.coverUrl = e.url;
    p.artAttempted = e.attempted;
    p.phase = "完成";
  }
}
async function run() {
  if (busy.value) return;
  error.value = "";
  if (names.value.length < 1 || names.value.length > 50) {
    error.value = "请输入 1 至 50 个文件名。";
    return;
  }
  if (names.value.some((s) => /[\\/:]/.test(s) || [...s].length > 255)) {
    error.value = "只填写文件名，不含目录，每行最多 255 个字符。";
    return;
  }
  const controller = new AbortController();
  active = controller;
  busy.value = true;
  submittedNames.value = names.value.join("\n");
  received.value = false;
  stopped.value = false;
  files.value = [];
  previews.value = [];
  try {
    const response = await requestResponse("/playground", {
      method: "POST",
      body: JSON.stringify({ filenames: names.value }),
      signal: controller.signal,
      cache: "no-store",
    });
    const reader = response.body?.getReader();
    if (!reader) throw Error("浏览器未提供响应流。");
    const decoder = new TextDecoder();
    let pending = "",
      complete = false;
    for (;;) {
      const { done, value } = await reader.read();
      pending += decoder.decode(value, { stream: !done });
      const lines = pending.split("\n");
      pending = lines.pop()!;
      for (const line of lines) {
        if (!line.trim()) continue;
        const event = JSON.parse(line) as Update;
        update(event);
        if (event.type === "done") complete = true;
      }
      if (done) break;
    }
    if (!complete) throw Error("连接提前关闭，已收到的结果保留。");
  } catch (e) {
    if (controller.signal.aborted) stopped.value = true;
    else error.value = e instanceof Error ? e.message : "模拟刮削失败";
    for (const p of previews.value)
      if (p.phase !== "完成") {
        p.phase = "已中断";
        p.source = "";
      }
  } finally {
    active = undefined;
    busy.value = false;
  }
}
function artUrl(p: Preview) {
  for (const v of [p.coverUrl, p.data.big_cover, p.data.cover]) {
    if (typeof v !== "string") continue;
    try {
      const u = new URL(v);
      if (
        ["http:", "https:"].includes(u.protocol) &&
        !u.username &&
        !u.password
      )
        return u.href;
    } catch {
      /* malformed provider URL */
    }
  }
  return undefined;
}
</script>
<template>
  <section class="playground">
    <div class="page-heading"><h1>模拟刮削</h1></div>
    <form class="play-input" @submit.prevent="run">
      <div class="play-label">
        <label for="play-names">文件名</label>
        <span id="play-count" :class="names.length > 50 ? 'text-danger' : 'muted'">
          每行一个 · {{ names.length }} / 50
        </span>
      </div>
      <textarea
        ref="nameInput"
        id="play-names"
        v-model="input"
        rows="5"
        :disabled="busy"
        :placeholder="example"
        aria-describedby="play-count play-note"
        :aria-invalid="names.length > 50"
        spellcheck="false"
      />
      <p id="play-note" class="muted">按同一目录预览，使用已保存的设置。模拟会联网查询已启用的来源，不改动文件或媒体库。</p>
      <div v-if="busy">
        <span v-if="previews.length">已完成 {{finished}} / {{previews.length}} 项 · </span>切换页面后模拟会继续
        <progress aria-label="模拟刮削进度" :max="previews.length || undefined" :value="previews.length ? finished : undefined"/>
      </div>
      <div class="actions">
        <button v-if="!input.trim() && !busy" type="button" class="text-action" @click="fillExample">
          <AppIcon name="plus" />填入示例
        </button>
        <span v-if="stopped" role="status">已停止模拟</span>
        <button v-if="busy" type="button" @click="stop">停止模拟</button>
        <button type="submit" class="primary" :disabled="busy">
          <AppIcon :name="busy ? 'clock' : 'play'" />
          {{ busy ? "正在模拟…" : "开始模拟" }}
        </button>
      </div>
      <p v-if="error" role="alert" class="feedback error">{{ error }}</p>
    </form>
    <template v-if="received">
      <p v-if="submittedNames !== names.join('\n')" class="feedback warning" role="status">
        文件名已修改。下方仍是上次模拟的结果。
      </p>
      <section aria-labelledby="play-files">
        <h2 id="play-files">文件识别</h2>
        <p role="status">
          {{ files.length }} 个文件 · {{ videos }} 个视频 ·
          {{ previews.length }} 个待查番号
        </p>
        <table>
          <thead>
            <tr>
              <th>文件名</th>
              <th>版本后缀</th>
              <th>番号</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(f, i) in files" :key="i">
              <td>{{ f.name }}<small class="cell-note">{{ fileLabels[f.kind] }}</small></td>
              <td>
                <template v-if="f.suffix">
                  <span v-if="f.suffix.raw !== f.suffix.standard">{{ f.suffix.raw }} → </span><strong>{{ f.suffix.standard }}</strong>
                  <small v-if="f.suffix.genres.length" class="cell-note">类别 · {{ f.suffix.genres.join("、") }}</small>
                  <small v-if="f.suffix.tags.length" class="cell-note">标签 · {{ f.suffix.tags.join("、") }}</small>
                </template>
                <span v-else class="muted">{{ f.kind === "other" ? "—" : "未匹配" }}</span>
              </td>
              <td>
                {{ f.identifier || (f.kind === "video" ? "未识别" : "—")
                }}<small v-if="f.disc != null" class="cell-note">第 {{ f.disc }} 片</small>
              </td>
            </tr>
          </tbody>
        </table>
        <p v-if="!previews.length" class="muted">没有识别出可查询的番号。</p>
      </section>
      <section v-if="previews.length" aria-labelledby="play-results">
        <h2 id="play-results">刮削结果</h2>
        <article v-for="p in previews" :key="p.id" class="play-result">
          <div class="result-heading">
            <h3>{{ p.id }}</h3>
            <small role="status">{{ p.phase }} {{ p.source }}</small>
          </div>
          <div class="preview-grid">
            <figure v-if="p.thumbnail || artUrl(p)">
              <img
                v-if="p.thumbnail"
                :src="p.thumbnail"
                :alt="p.id + ' 的海报预览'"
              />
              <figcaption>
                <span v-if="!p.thumbnail && p.artAttempted"
                  >海报预览加载失败 · </span
                ><a
                  v-if="artUrl(p)"
                  :href="artUrl(p)"
                  target="_blank"
                  rel="noopener noreferrer"
                  >查看来源封面</a
                >
              </figcaption>
            </figure>
            <div class="preview-fields">
              <p v-if="p.phase === '完成' && !Object.keys(p.data).length">
                {{
                  p.evidence.length
                    ? "没有来源返回元数据。"
                    : "当前分组未启用来源。"
                }}
              </p>
              <dl v-if="Object.keys(p.data).length">
                <template v-for="(value, key) in p.data" :key="key"
                  ><dt>{{ fieldLabels[key] || key }}</dt>
                  <dd>
                    {{ text(value) }}
                    <small class="muted">{{ text(p.origins[key]) }}</small>
                  </dd></template
                >
              </dl>
              <small
                class="muted"
                v-if="
                  p.phase === '完成' && Object.keys(p.data).length && !artUrl(p)
                "
                >来源未返回封面。</small
              >
            </div>
          </div>
          <div v-if="p.output" class="output-preview">
            <h4>媒体服务器输出预览</h4>
            <small class="muted">{{ modeLabels[p.output.mode] }} · {{ p.output.mode === "metadata_only" ? "相对于源目录" : "相对于输出目录" }}</small>
            <PlanDestination v-if="p.output.destination" :destination="p.output.destination" />
            <p v-else-if="p.output.mode !== 'metadata_only' && !p.output.conflicts.length" class="muted">当前没有匹配的规则或默认媒体库。以下路径为命名预览。</p>
            <p v-for="(problem, i) in p.output.conflicts" :key="'conflict-' + i" class="feedback error">{{ problem }}</p>
            <p v-for="(warning, i) in p.output.warnings" :key="'warning-' + i">{{ warning }}</p>
            <ul v-if="p.output.targets.length" class="output-paths">
              <li v-for="(item, i) in p.output.targets" :key="i">
                <small class="muted">{{ fileLabels[item.kind] || item.kind }}</small>
                <code>{{ item.target }}</code>
              </li>
            </ul>
            <p v-else-if="!p.output.conflicts.length">当前设置没有要输出的文件。</p>
            <details v-if="p.output.nfo">
              <summary>查看 NFO 内容</summary>
              <pre>{{ p.output.nfo }}</pre>
            </details>
          </div>
          <details
            v-if="p.evidence.length"
            :open="p.phase === '完成' && !Object.keys(p.data).length"
          >
            <summary>来源结果（{{ p.evidence.length }}）</summary>
            <ul>
              <li v-for="e in p.evidence" :key="e.source">
                <strong>{{ e.source }}</strong> · {{ label(e.status) }}
                <span v-if="e.error">· {{ e.error }}</span>
              </li>
            </ul>
          </details>
        </article>
      </section>
    </template>
  </section>
</template>
<style scoped>
.playground {
  max-width: 78rem;
  overflow-wrap: anywhere;
}
.play-input,
.play-result {
  display: grid;
  gap: var(--space-4);
  padding: var(--panel-padding);
  box-shadow: var(--panel-shadow);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  background: var(--surface);
}
.play-label {
  display: flex;
  justify-content: space-between;
  align-items: center;
}
.play-input label {
  font-size: var(--text-md);
  font-weight: var(--weight-semibold);
}
.play-input + .feedback {
  margin-top: var(--space-4);
}
.play-input textarea {
  width: 100%;
  resize: vertical;
  box-sizing: border-box;
  font-family: var(--font-mono), var(--font-ui);
  line-height: 1.9;
  padding: var(--space-4) var(--space-5);
  background: var(--subtle);
}
.actions {
  border-top: 1px solid var(--hairline);
  padding-top: var(--space-4);
}
.actions .primary {
  margin-inline-start: auto;
}
.actions .app-icon {
  width: var(--icon-sm);
  height: var(--icon-sm);
}
.actions,
.result-heading {
  display: flex;
  align-items: center;
  gap: var(--space-3);
  flex-wrap: wrap;
}
.result-heading {
  justify-content: space-between;
}
.result-heading h3 {
  margin: 0;
}
.playground section {
  margin-block-start: var(--space-6);
}
.play-result + .play-result {
  margin-top: var(--space-4);
}
table {
  width: 100%;
  border-collapse: collapse;
  text-align: start;
  table-layout: fixed;
}
th:first-child {
  width: 44%;
}
.cell-note { display: block; color: var(--muted); }
.output-preview { min-width: 0; border-top: 1px solid var(--border); padding-top: var(--space-3); }
.output-preview h4 { margin: 0 0 var(--space-1); }
.output-paths { list-style: none; padding: 0; }
.output-paths li { display: grid; grid-template-columns: 6em minmax(0, 1fr); gap: var(--space-2); padding-block: 0.25rem; }
.output-preview pre { white-space: pre-wrap; overflow-wrap: anywhere; font-size: 0.85rem; }
th,
td {
  padding: 0.6rem 0.35rem;
  border-bottom: 1px solid var(--border);
  text-align: start;
}
.preview-grid {
  display: flex;
  align-items: flex-start;
  gap: var(--space-4);
}
.preview-fields {
  flex: 1;
  min-width: 0;
}
figure {
  width: min(13rem, 35%);
  margin: 0;
}
figure img {
  display: block;
  width: 100%;
  height: auto;
  margin-bottom: 0.4rem;
}
dl {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  gap: 0.45rem 1rem;
  margin: 0;
}
dd {
  margin: 0;
  white-space: pre-wrap;
}
dd small {
  font-size: 0.75rem;
}
details summary {
  cursor: pointer;
}
details ul {
  margin-bottom: 0;
  padding-inline-start: 1.2rem;
}
@media (max-width: 600px) {
  .preview-grid {
    display: block;
  }
  figure {
    width: min(100%, 14rem);
    margin: 0 0 1rem;
  }
  .play-input,
  .play-result {
    padding: var(--space-3);
  }
  dl {
    column-gap: 0.6rem;
  }
}
</style>
