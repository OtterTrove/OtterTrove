export function taskResultJson(value: unknown, names: Record<string, string> = {}) {
  return JSON.stringify(
    value,
    (key, entry) => {
      if (typeof entry === "object" && entry && "media_id" in entry) {
        const { media_id, ...fields } = entry;
        return { 影片: names[media_id], ...fields };
      }
      if (/^(id|(?:job|plan|preview_plan|movie|translation|library|media_library|file)_id|digest|sha256|source_sha256|request_hash)$/.test(key))
        return undefined;
      if (
        key === "diagnostic" &&
        entry?.provider === "cloudflare" &&
        "ray_id" in entry
      ) {
        const { ray_id, ...fields } = entry;
        return fields;
      }
      return entry;
    },
    2,
  );
}

/** Suggestions use only reported evidence. The list stays compact until a source is expanded. */
export function sourceNextStep(status: string, detail = "") {
  if (status === "challenge_required")
    return "站点要求人机验证。自动检测已停止，可暂用其他已启用来源。";
  if (status === "geoblocked" || /^HTTP 451\b/.test(detail))
    return "站点限制了当前服务端出口的访问。可查看其他来源的结果。";
  if (status === "rate_limited")
    return "请等待冷却结束后再检测，避免连续提交样本。";
  if (status === "authentication_required")
    return "检查此来源所需的访问权限和已配置的凭据。";
  if (status === "blocked")
    return "站点拒绝了本次请求。只有响应提供拦截原因或规则码时，这里才能进一步定位。";
  if (status === "network_error" || status === "deadline_exceeded")
    return "检查运行引擎的设备能否连接站点，再核对工作台的代理与超时设置。";
  if (status === "parse_error")
    return "已保存这次失败。可用另一个有效样本复核，并在任务详情查看失败阶段。";
  return "";
}
