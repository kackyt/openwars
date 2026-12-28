import { Title } from "@mantine/core";
import type { ReactNode } from "react";
import { sectionHeader, sectionTitle } from "./parts.css";

interface SectionProps {
  title: string;
  /** 見出しの右端に置く操作 */
  action?: ReactNode;
  children: ReactNode;
}

/** 見出しの付いた、欄の中のまとまり。 */
export const Section = ({ title, action, children }: SectionProps) => (
  <section>
    <div className={sectionHeader}>
      <Title order={4} className={sectionTitle}>
        {title}
      </Title>
      {action}
    </div>
    {children}
  </section>
);
