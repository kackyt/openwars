import { Text } from "@mantine/core";
import type { ReactNode } from "react";
import type { Planned } from "../types";

interface PlannedViewProps<T> {
  planned: Planned<T>;
  children: (value: T) => ReactNode;
}

/** 計画の中身を表示します。計画がなければ、エンジンが返した言葉（「計画なし」など）をそのまま出します。 */
export const PlannedView = <T,>({ planned, children }: PlannedViewProps<T>) =>
  planned.status === "planned" ? (
    children(planned.value)
  ) : (
    <Text size="sm" c="dimmed">
      {planned.note}
    </Text>
  );
