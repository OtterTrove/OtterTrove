interface FilterField {
  label: string;
  alias: string;
  hue: number;
  extraLabel?: string;
  suggest?: boolean;
  contains?: boolean;
}

export const fieldGroups: readonly {
  label: string;
  icon: string;
  fields: FilterField[];
}[] = [
  {
    label: "人物与出品",
    icon: "people",
    fields: [
      { label: "演员", alias: "actor", hue: 326, suggest: true },
      { label: "导演", alias: "director", hue: 302, suggest: true },
      { label: "片商", alias: "studio", hue: 269, suggest: true },
      { label: "发行商", alias: "publisher", hue: 174, suggest: true },
      { label: "系列", alias: "set", hue: 229, suggest: true },
    ],
  },
  {
    label: "内容与标识",
    icon: "film",
    fields: [
      { label: "标题", alias: "title", hue: 211, contains: true },
      { label: "原标题", alias: "originaltitle", hue: 191, contains: true },
      { label: "番号", alias: "identifier", hue: 28, contains: true },
      { label: "简介", alias: "plot", hue: 247, contains: true },
      { label: "标签", alias: "tag", hue: 96, suggest: true },
    ],
  },
  {
    label: "影片属性",
    icon: "settings",
    fields: [
      {
        label: "类型",
        alias: "genre",
        hue: 129,
        extraLabel: "类别",
        suggest: true,
      },
      { label: "年份", alias: "year", hue: 51 },
      { label: "发行日期", alias: "premiered", hue: 67 },
      { label: "评分", alias: "rating", hue: 351 },
      { label: "时长", alias: "runtime", hue: 151 },
    ],
  },
];
export const filterFields = fieldGroups.flatMap((group) => group.fields);

export function comparisonOptions(alias: string) {
  const ordered = ["year", "rating", "runtime", "premiered"].includes(alias);
  return [
    { value: ":", label: ordered ? "等于" : "完全匹配" },
    ...(ordered
      ? [
          { value: ">=", label: "大于等于" },
          { value: "<=", label: "小于等于" },
          { value: ">", label: "大于" },
          { value: "<", label: "小于" },
        ]
      : [{ value: "~", label: "包含" }]),
    { value: "?", label: "有值" },
  ];
}

export function filterValue(
  alias: string,
  value: string,
): { text: string } | { error: string } {
  const text = value.trim();
  if (alias === "year" && !/^\d{4}$/u.test(text))
    return { error: "请输入四位年份" };
  if (alias === "rating" || alias === "runtime") {
    if (
      !/^(?:\d+(?:\.\d*)?|\.\d+)$/u.test(text) ||
      !Number.isFinite(Number(text))
    ) {
      return {
        error:
          alias === "rating" ? "请输入非负数字作为评分" : "请输入非负分钟数",
      };
    }
  }
  if (alias !== "premiered") return { text };

  const match = /^(\d{4})(?:-(\d{1,2})(?:-(\d{1,2}))?)?$/u.exec(text);
  if (!match) return { error: "请按所选精度填写日期，年份须为四位数字" };
  const [, year, month, day] = match;
  if (!month) return { text: year };
  const m = Number(month);
  if (m < 1 || m > 12) return { error: "月份须在 1 至 12 之间" };
  if (day) {
    const y = Number(year);
    const leap = y % 4 === 0 && (y % 100 !== 0 || y % 400 === 0);
    const last = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][
      m - 1
    ];
    if (Number(day) < 1 || Number(day) > last)
      return { error: "该月份没有这一天" };
  }
  return {
    text:
      year +
      "-" +
      month.padStart(2, "0") +
      (day ? "-" + day.padStart(2, "0") : ""),
  };
}
