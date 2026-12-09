import type { RoutingPolicy } from "../types";
import SegmentedSwitch, { type SegmentedOption } from "./SegmentedSwitch";

const options: ReadonlyArray<SegmentedOption<RoutingPolicy>> = [
  {
    value: "direct",
    label: "直连",
    title: "暂停全部规则，所有流量直接使用本地网络",
  },
  {
    value: "split",
    label: "分流",
    title: "按规则分流，未命中流量使用单独设置的默认处理",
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
  onChange: (value: RoutingPolicy) => unknown;
}) {
  return (
    <SegmentedSwitch
      className="policy-switch"
      ariaLabel="路由模式"
      options={options}
      value={value}
      disabled={disabled}
      onChange={onChange}
    />
  );
}
