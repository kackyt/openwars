import { MantineProvider } from "@mantine/core";
import { act, render } from "@testing-library/react";
import type { ReactNode } from "react";
import { settle } from "./game";

/** Mantine の部品を使う画面を表示し、予約した問い合わせが終わるまで待ちます。 */
export const show = async (children: ReactNode) => {
  const result = render(<MantineProvider>{children}</MantineProvider>);
  await act(settle);
  return result;
};
