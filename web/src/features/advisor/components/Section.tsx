import { Title } from "@mantine/core";
import type { ReactNode } from "react";

interface SectionProps {
  title: string;
  children: ReactNode;
}

/** 見出しの付いた、欄の中のまとまり。 */
export const Section = ({ title, children }: SectionProps) => (
  <section>
    <Title order={4} size="xs" c="dimmed" mb={4}>
      {title}
    </Title>
    {children}
  </section>
);
