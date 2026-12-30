import { acceptHMRUpdate, defineStore } from "pinia";
import { onScopeDispose, watch } from "vue";

export type PosterBlur = "all" | "restricted" | "none";

function read(key: string) {
  try {
    return localStorage.getItem("ottertrove:" + key);
  } catch {
    return null;
  }
}
function persist(key: string, value: string) {
  try {
    localStorage.setItem("ottertrove:" + key, value);
  } catch {
    /* Storage is optional. */
  }
}
export const usePreferences = defineStore("preferences", {
  state: () => {
    const saved = read("theme");
    const savedPosterBlur = read("posterBlur");
    const posterBlur: PosterBlur =
      savedPosterBlur === "restricted" || savedPosterBlur === "none"
        ? savedPosterBlur
        : "all";
    return {
      theme: saved === "light" || saved === "dark" ? saved : "system",
      systemDark: matchMedia("(prefers-color-scheme: dark)").matches,
      density: read("density") === "compact" ? "compact" : "standard",
      collapsed: read("collapsed") === "true",
      posterBlur,
      syncNfo: read("syncNfo")==="true",
    };
  },
  getters: {
    effectiveTheme: (state) =>
      state.theme === "system"
        ? state.systemDark
          ? "dark"
          : "light"
        : state.theme,
  },
  actions: {
    toggleTheme() {
      this.theme = this.effectiveTheme === "dark" ? "light" : "dark";
    },
  },
});

if (import.meta.hot)
  import.meta.hot.accept(acceptHMRUpdate(usePreferences, import.meta.hot));

// Bind browser effects once per app shell. Watch the live store across hot updates.
export function usePreferenceEffects() {
  const preferences = usePreferences();
  const system = matchMedia("(prefers-color-scheme: dark)");
  const syncSystem = () => {
    preferences.systemDark = system.matches;
  };
  syncSystem();
  system.addEventListener("change", syncSystem);
  onScopeDispose(() => system.removeEventListener("change", syncSystem));
  watch(
    () => preferences.effectiveTheme,
    (value) => {
      document.documentElement.dataset.theme = value;
    },
    { immediate: true },
  );
  watch(
    () => preferences.density,
    (value) => {
      document.documentElement.dataset.density = value;
    },
    { immediate: true },
  );
  watch(
    () => preferences.theme,
    (value) => persist("theme", value),
  );
  watch(
    () => preferences.density,
    (value) => persist("density", value),
  );
  watch(
    () => preferences.collapsed,
    (value) => persist("collapsed", String(value)),
  );
  watch(
    () => preferences.posterBlur,
    (value) => persist("posterBlur", value),
  );
  watch(()=>preferences.syncNfo,(value)=>persist("syncNfo",String(value)));
  return preferences;
}
