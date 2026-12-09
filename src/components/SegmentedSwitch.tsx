import { memo } from "react";
import { useIntent } from "../hooks/useIntent";
import { useSlidingThumb } from "../hooks/useSlidingThumb";
import { cx } from "../utils";

export type SegmentedOption<T extends string> = {
  value: T;
  label: string;
  title?: string;
};

/**
 * Instant segmented switch: the thumb moves on the click frame (intent), the
 * real value catches up when the backend confirms, and a failed commit simply
 * falls back to the confirmed value. One persistent thumb, no shared-layout
 * animation, constant label weight (no reflow between states).
 */
function SegmentedSwitchInner<T extends string>({
  options,
  value,
  onChange,
  disabled,
  ariaLabel,
  className,
}: {
  options: ReadonlyArray<SegmentedOption<T>>;
  value: T;
  onChange: (value: T) => unknown;
  disabled?: boolean;
  ariaLabel: string;
  className?: string;
}) {
  const [shown, setShown, pending] = useIntent(value, onChange);
  const { ref, thumbProps } = useSlidingThumb<HTMLDivElement>(shown);

  return (
    <div
      ref={ref}
      className={cx("hz4-topbar-seg", className, pending && "is-pending")}
      role="group"
      aria-label={ariaLabel}
      aria-busy={pending || undefined}
    >
      <i className="slide-thumb hz4-topbar-pill" {...thumbProps} />
      {options.map((option) => {
        const active = shown === option.value;
        return (
          <button
            key={option.value}
            type="button"
            className={cx(active && "active")}
            aria-pressed={active}
            data-thumb-active={active ? "true" : undefined}
            disabled={disabled}
            title={option.title}
            onClick={() => {
              if (!active) setShown(option.value);
            }}
          >
            <span>{option.label}</span>
          </button>
        );
      })}
    </div>
  );
}

const SegmentedSwitch = memo(SegmentedSwitchInner) as typeof SegmentedSwitchInner;
export default SegmentedSwitch;
