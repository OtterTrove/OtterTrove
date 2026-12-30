import { shallowRef } from "vue";
export type Page =
  | "workbench"
  | "media"
  | "library"
  | "review"
  | "plan"
  | "jobs"
  | "playground"
  | "sources"
  | "settings"
  | "missing";
export interface LocationState {
  page: Page;
  id: string;
  section: string;
  params: URLSearchParams;
  hash: string;
}
function decode(value: string) {
  try {
    return decodeURIComponent(value);
  } catch {
    return value;
  }
}
function parse(hash: string): LocationState {
  const raw = hash.replace(/^#/, "") || "/workbench";
  const [path, search = ""] = raw.split("?");
  const parts = path.split("/").filter(Boolean);
  let page: Page = (
    [
      "workbench",
      "media",
      "library",
      "jobs",
      "playground",
      "sources",
      "settings",
    ].includes(parts[0])
      ? parts[0]
      : "missing"
  ) as Page;
  if (parts[0] === "media" && parts[1]) page = "review";
  if (parts[0] === "plans" && parts[1]) page = "plan";
  return {
    page,
    id: parts[1] ? decode(parts[1]) : "",
    section:
      parts[0] === "settings"
        ? parts[1] || "output"
        : new URLSearchParams(search).get("section") || "review",
    params: new URLSearchParams(search),
    hash: "#" + raw,
  };
}
export const locationState = shallowRef(parse(location.hash));
export const lastMediaHash = shallowRef("/media");
let guard: (next: LocationState) => Promise<boolean> = async () => true;
export function navigationGuard(value: typeof guard) {
  guard = value;
}
export function desktopScrollArea() {
  return document.querySelector<HTMLElement>("[data-desktop-chrome] #app");
}
export async function navigate(path: string, replace = false) {
  const next = parse(path.startsWith("#") ? path : "#" + path);
  if (next.hash === locationState.value.hash) return true;
  if (!(await guard(next))) return false;
  const previous = locationState.value;
  history[replace ? "replaceState" : "pushState"](null, "", next.hash);
  locationState.value = next;
  if (previous.page !== next.page || previous.id !== next.id) {
    (desktopScrollArea() ?? window).scrollTo({ top: 0 });
    requestAnimationFrame(() =>
      document
        .querySelector<HTMLElement>("#main")
        ?.focus({ preventScroll: true }),
    );
  }
  return true;
}
export function startNavigation() {
  if (location.hash && location.hash !== locationState.value.hash)
    history.replaceState(null, "", locationState.value.hash);
  const listener = async () => {
    const next = parse(location.hash);
    if (next.hash === locationState.value.hash) {
      if (location.hash !== next.hash)
        history.replaceState(null, "", next.hash);
      return;
    }
    const previous = locationState.value;
    history.replaceState(null, "", previous.hash);
    if (await guard(next)) {
      history.replaceState(null, "", next.hash);
      locationState.value = next;
    }
  };
  window.addEventListener("popstate", listener);
  window.addEventListener("hashchange", listener);
  return () => {
    window.removeEventListener("popstate", listener);
    window.removeEventListener("hashchange", listener);
  };
}
