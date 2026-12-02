import type { LlmCall } from "../../shared/api";
import styles from "./OverviewBreakdown.module.scss";

type BreakdownItem = { label: string; calls: number; tokens: number; failed: number };

export function OverviewBreakdown({ calls }: { calls: LlmCall[] }) {
  const groups = [
    [t("按供应商"), groupCalls(calls, (call) => call.provider_url)],
    [t("按模型"), groupCalls(calls, (call) => call.display_name)],
    [t("按会话"), groupCalls(calls, (call) => call.conversation_id)],
  ] as const;
  return <section className={styles.root} aria-label={t("调用分组统计")}>
    {groups.map(([title, items]) => <div className={styles.group} key={title}>
      <h2>{title}</h2>
      <div className={styles.list}>
        {items.length === 0 && <div className={styles.empty}>{t("暂无数据")}</div>}
        {items.map((item) => <BreakdownRow key={item.label} item={item} maximum={items[0]?.calls ?? 1} />)}
      </div>
    </div>)}
  </section>;
}

function groupCalls(calls: LlmCall[], key: (call: LlmCall) => string): BreakdownItem[] {
  const groups = new Map<string, BreakdownItem>();
  for (const call of calls) {
    const label = key(call) || t("未知");
    const previous = groups.get(label) ?? { label, calls: 0, tokens: 0, failed: 0 };
    previous.calls += 1;
    previous.tokens += call.total_tokens ?? 0;
    previous.failed += call.status === "completed" ? 0 : 1;
    groups.set(label, previous);
  }
  return [...groups.values()].sort((left, right) => right.calls - left.calls || right.tokens - left.tokens).slice(0, 6);
}

function BreakdownRow({ item, maximum }: { item: BreakdownItem; maximum: number }) {
  return <div className={styles.row} title={item.label}>
    <div className={styles.rowHeader}><strong>{item.label}</strong><span>{item.calls} {t("次")}</span></div>
    <div className={styles.track}><span style={{ width: `${Math.max(4, (item.calls / maximum) * 100)}%` }} /></div>
    <small>{formatNumber(item.tokens)} Token · {item.failed} {t("异常")}</small>
  </div>;
}

function formatNumber(value: number) {
  return new Intl.NumberFormat().format(value);
}
