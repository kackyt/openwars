import { Title } from "@mantine/core";
import type { ReactNode } from "react";
import { sectionTitle } from "./parts.css";

interface SectionProps {
  title: string;
  children: ReactNode;
}

/** 見出しの付いた、欄の中のまとまり。 */
export const Section = ({ title, children }: SectionProps) => (
  <section>
    <Title order={4} className={sectionTitle}>
      {title}
    </Title>
    {children}
  </section>
);
