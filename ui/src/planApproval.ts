import { inject, type InjectionKey } from "vue";
import { request, submit, type Plan, type Media, type MediaItem } from "./api";

type OpenPreview = (
  items: (Media | MediaItem)[],
  submitted?: (id: string) => void,
) => void;
export const previewKey: InjectionKey<OpenPreview> = Symbol("preview");
export function usePreview() {
  return inject(previewKey)!;
}

export interface PlanJournal {
  operations: {
    position: number;
    status: string;
    digest?: string | null;
    detail: unknown;
  }[];
  restore_checks: {
    position: number;
    checked_at: number;
    error?: string;
  }[];
  live_file_check: boolean;
}

// A confirmed plan already owns its output paths. Retry only the job submission.
export async function submitPlan(
  plan: Plan,
  key: string,
  onConfirmed: (confirmed: Plan) => void,
) {
  if (plan.status === "draft") {
    const confirmed = await request<Plan>(`/plans/${plan.id}/confirm`, {
      method: "POST",
    });
    onConfirmed(confirmed);
  }
  return submit({ kind: "organize", plan_id: plan.id }, key);
}
