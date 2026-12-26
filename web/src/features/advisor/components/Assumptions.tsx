import { Text } from "@mantine/core";

/** 予測の前提。画面には出さない項目名を説明する行（LLM 向け）は除きます。 */
export const Assumptions = ({ lines }: { lines: string[] }) => (
  <div>
    {lines
      .filter((line) => !line.includes("other_"))
      .map((line) => (
        <Text key={line} size="xs" c="dimmed">
          {line}
        </Text>
      ))}
  </div>
);
