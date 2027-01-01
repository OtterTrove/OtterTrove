const defaultSection = { id: "output", title: "输出与命名", icon: "settings" };
export const sectionGroups = [
  {
    title: "目录与扫描",
    sections: [
      { id: "work-directories", title: "工作目录", icon: "media" },
      { id: "libraries", title: "媒体库", icon: "library" },
      { id: "scanner", title: "扫描与识别", icon: "search" },
      { id: "suffix", title: "后缀识别", icon: "file" },
    ],
  },
  {
    title: "整理与输出",
    sections: [
      defaultSection,
      { id:"nfo-mappings", title:"NFO 字段映射", icon:"list" },
      { id: "output-rules", title: "输出规则", icon: "list" },
      { id: "compatibility", title: "媒体服务器兼容", icon: "monitor" },
    ],
  },
  {
    title: "服务与管理",
    sections: [
      { id: "network", title: "网络与任务", icon: "sources" },
      { id: "translation", title: "翻译", icon: "translate" },
      { id: "access", title: "登录与访问", icon: "lock" },
      { id: "external", title: "外部应用", icon: "plug" },
      { id: "system", title: "更新、备份与诊断", icon: "archive" },
    ],
  },
];
export const sections = sectionGroups.flatMap((group) => group.sections);
export function resolveSettingsSection(id?: string) {
  return sections.find((item) => item.id === id) ?? defaultSection;
}

export const sectionKeywords: Record<string, string> = {
  "work-directories": "添加工作目录与扫描路径",
  libraries: "添加媒体库与默认输出目录",
  scanner: "文件大小、扩展名与忽略规则",
  suffix: "版本、标签与类别",
  output: "命名模板、移动、复制、硬链接与源文件校验",
  "nfo-mappings": "类别、标签、替换和移除",
  "output-rules": "媒体库分配与规则优先级",
  compatibility: "Plex、Jellyfin、Emby、Kodi、NFO 与剧照",
  network: "代理、超时、并发与 CA 证书",
  translation: "翻译服务与凭据",
  access: "管理员密码与免密登录",
  external: "外部应用与 API",
  system: "软件版本、检查更新、GitHub、数据库、恢复与诊断",
};
