import { inject, ref, type Ref } from "vue";

export const sessionKey = Symbol("authenticated-session");
export function useSessionEnabled(): Ref<boolean> {
  return inject<Ref<boolean>>(sessionKey, ref(true));
}
