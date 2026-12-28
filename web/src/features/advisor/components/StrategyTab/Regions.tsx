import { Button, Text } from "@mantine/core";
import { useState } from "react";
import { formatCell } from "../../labels";
import { sameCell } from "../../moves";
import { useAdvisorStore } from "../../store/advisorStore";
import type { Region } from "../../types";
import { list } from "../parts.css";
import { Section } from "../Section";
import { TargetRow } from "../TargetRow";
import { RatioBar } from "./RatioBar";
import * as css from "./standing.css";

/** 地域の範囲は重なり得るので、地域の合計から全体の戦力は求めない。 */
export const Regions = ({ regions, faction }: { regions: Region[]; faction: string }) => {
  const [expanded, setExpanded] = useState(false);
  const pinned = useAdvisorStore((state) => state.pinned);
  if (!regions.length) return null;
  const featured = regions.filter((region) => region.featured);
  const selected = (region: Region) => pinned?.kind === "region" && sameCell(pinned.at, region.at);
  const shown = expanded
    ? regions
    : regions.filter((region) => region.featured || selected(region));
  return (
    <Section title="地域別の戦力比">
      {shown.length === 0 && (
        <Text size="xs" c="dimmed">
          両軍が集まる地域はまだありません。
        </Text>
      )}
      <ul className={list} aria-label="地域別の戦力比">
        {shown.map((region) => (
          <TargetRow
            key={formatCell(region.at)}
            target={{ kind: "region", at: region.at }}
            selected={selected(region)}
          >
            <span className={css.region}>
              <Text span size="sm">
                {formatCell(region.at)} 周辺
              </Text>
              <RatioBar own={region.own} enemy={region.enemy} faction={faction} labelled />
            </span>
          </TargetRow>
        ))}
      </ul>
      {featured.length < regions.length && (
        <Button
          size="compact-xs"
          variant="subtle"
          aria-expanded={expanded}
          onClick={() => setExpanded(!expanded)}
        >
          {expanded ? "代表地域に戻す" : `全地域を見る（${regions.length}）`}
        </Button>
      )}
    </Section>
  );
};
