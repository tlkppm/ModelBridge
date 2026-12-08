import type { EChartsCoreOption } from "echarts/core";
import { useEffect, useMemo, useState } from "react";
import { cn } from "../../../shared/lib/cn";
import { EChart, useChartTheme } from "../charts/EChart";

export interface CacheHitRateChartProps {
  rate: number | null;
  animationKey?: number;
  className?: string;
}

export function CacheHitRateChart({
  rate,
  animationKey = 0,
  className,
}: CacheHitRateChartProps) {
  const theme = useChartTheme();
  const hasValue = rate !== null && Number.isFinite(rate);
  const percentage = hasValue ? Math.max(0, Math.min(100, rate * 100)) : 0;
  const [displayedPercentage, setDisplayedPercentage] = useState(0);
  const label = hasValue ? `${percentage.toFixed(1)}%` : "--";
  const accessibleLabel = hasValue ? `${percentage.toFixed(2)}%` : "--";

  useEffect(() => {
    setDisplayedPercentage(0);
    let innerFrame = 0;
    const outerFrame = requestAnimationFrame(() => {
      innerFrame = requestAnimationFrame(() => setDisplayedPercentage(percentage));
    });
    return () => {
      cancelAnimationFrame(outerFrame);
      cancelAnimationFrame(innerFrame);
    };
  }, [animationKey, percentage]);

  const trackColor = theme.isLight ? "rgba(15, 23, 42, 0.08)" : "rgba(148, 163, 184, 0.16)";

  const option = useMemo<EChartsCoreOption>(
    () => ({
      animationDuration: 0,
      animationDurationUpdate: displayedPercentage > 0 ? 900 : 0,
      animationEasing: "cubicOut",
      animationEasingUpdate: "cubicOut",
      series: [
        {
          type: "gauge",
          min: 0,
          max: 100,
          startAngle: 90,
          endAngle: -270,
          center: ["50%", "50%"],
          radius: "92%",
          silent: true,
          pointer: { show: false },
          progress: {
            show: true,
            roundCap: true,
            width: 8,
            itemStyle: {
              color: displayedPercentage > 0 ? theme.success : "transparent",
            },
          },
          axisLine: {
            roundCap: true,
            lineStyle: {
              width: 8,
              color: [[1, trackColor]],
            },
          },
          axisTick: { show: false },
          splitLine: { show: false },
          axisLabel: { show: false },
          anchor: { show: false },
          title: { show: false },
          detail: { show: false },
          data: [{ value: displayedPercentage }],
        },
      ],
    }),
    [displayedPercentage, theme.success, trackColor],
  );

  return (
    <div
      className={cn("relative h-[78px] w-[78px] shrink-0 select-none", className)}
      role="img"
      aria-label={t("缓存命中率 {rate}", { rate: accessibleLabel })}
    >
      <EChart option={option} className="h-full w-full" />
      <div className="pointer-events-none absolute inset-0 flex items-center justify-center">
        <span className="text-[13px] font-semibold tracking-tight text-primary tabular-nums">
          {label}
        </span>
      </div>
    </div>
  );
}
