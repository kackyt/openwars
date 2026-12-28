/**
 * @file shares.ts
 * @description 候補の採点を、画面で比べやすい値に直します。
 */

const TOTAL = 100;

/**
 * 順位の高い順に並んだ点数を、合計 100 に比例配分します。
 *
 * 点数は桁も符号も場面ごとに違うので、いちばん低い点からの差で分けます。最下位は 0 です。
 * 順位は点数だけでは決まらず、下の順位のほうが点の高いことがあります。
 * その点は上の順位と同じとみなし、値の大きさと順位を食い違わせません。
 */
export const scoreShares = (scores: number[]): number[] => {
  let ceiling = Number.POSITIVE_INFINITY;
  const capped = scores.map((score) => {
    ceiling = Math.min(ceiling, score);
    return ceiling;
  });
  const gaps = capped.map((score) => score - ceiling);
  const sum = gaps.reduce((total, gap) => total + gap, 0);
  // 差がなければ等分する
  const exact = gaps.map((gap) => (sum === 0 ? TOTAL / scores.length : (TOTAL * gap) / sum));
  const shares = exact.map(Math.floor);
  // 切り捨てた分は、端数の大きい順（同じなら順位の高い順）に 1 ずつ戻す
  const rest = TOTAL - shares.reduce((total, share) => total + share, 0);
  exact
    .map((value, index) => ({ index, fraction: value - shares[index] }))
    .sort((a, b) => b.fraction - a.fraction || a.index - b.index)
    .slice(0, rest)
    .forEach(({ index }) => {
      shares[index] += 1;
    });
  return shares;
};
