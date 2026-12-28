import type { ReactNode } from "react";
import { type AdvisorTarget, useAdvisorStore } from "../../store/advisorStore";
import { button, footerCell, row, text } from "./index.css";

interface TargetRowProps {
  target: AdvisorTarget;
  selected: boolean;
  /** 番号や印 */
  mark?: ReactNode;
  icon?: ReactNode;
  children: ReactNode;
  /** 行の右端の数値 */
  result?: ReactNode;
  /** 行を押す操作とは別の操作 */
  action?: ReactNode;
  /** 本文の下に置く操作。右端の操作と押し間違えないように離す */
  footer?: ReactNode;
}

/**
 * 一覧の行コンポーネント
 * 触れている間はその対象をマップに強調し、押すと選んだままにします。もう一度押すと外します。
 */
export const TargetRow = (props: TargetRowProps) => {
  const { target, selected, mark, icon, children, result, action, footer } = props;
  const pin = useAdvisorStore((state) => state.pin);
  const hover = useAdvisorStore((state) => state.hover);

  return (
    <li
      className={row}
      data-selected={selected}
      onMouseEnter={() => hover(target)}
      onMouseLeave={() => hover(null)}
    >
      <button
        type="button"
        className={button}
        aria-pressed={selected}
        onClick={() => pin(selected ? null : target)}
        onFocus={() => hover(target)}
        onBlur={() => hover(null)}
      >
        {mark}
        {icon}
        <span className={text}>{children}</span>
        {result}
      </button>
      {action}
      {footer && <div className={footerCell}>{footer}</div>}
    </li>
  );
};
