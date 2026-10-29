import type { RoutingPolicy } from "../types";
import { cx } from "../utils";

const options: Array<{ value: RoutingPolicy; label: string; title: string }> = [
  {
    value: "direct",
    label: "直连",
    title: "未命中规则时使用本地网络",
  },
  {
    value: "proxy",
    label: "代理",
    title: "未命中规则时使用所选地区代理出口",
  },
  {
    value: "global",
    label: "全局",
    title: "忽略全部规则，所有流量使用代理出口",
  },
];

export default function RoutingPolicySwitch({
  value,
  disabled,
  onChange,
}: {
  value: RoutingPolicy;
  disabled?: boolean;
  onChange: (value: RoutingPolicy) => void;
}) {
  return (
    <div className="segmented compact-mode policy-switch" role="group" aria-label="分流模式">
      {options.map((option) => (
        <button
          key={option.value}
          type="button"
          className={cx(value === option.value && "active")}
          disabled={disabled}
          title={option.title}
          onClick={() => onChange(option.value)}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}
