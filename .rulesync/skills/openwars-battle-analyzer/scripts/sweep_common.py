"""対局スイープ結果を読む分析スクリプトの共通部品。

- `--input 名前=結果ディレクトリ[@変種]` の解釈と、`games/**/seed*.json` の厳密な読込
- 評価対象（metadata.subject）の側の決定
- マスターデータ（unit.csv / weapon.csv）からの兵種分類（兵種名を決め打ちしない）
- 盤面距離（hex は odd-r オフセット、square はマンハッタン。engine/src/resources/grid.rs と同じ）
- 平均と母標準偏差
"""

from __future__ import annotations

import csv
import json
import math
import sys
from pathlib import Path


def fail(message: str) -> None:
    """検証失敗は集計せず停止する（欠損を黙って無視しない）。"""
    print(f"ERROR: {message}", file=sys.stderr)
    sys.exit(2)


def mean_pstd(values: list[float]) -> str:
    """`平均±母標準偏差 (n)` の文字列。空なら `欠損`。"""
    if not values:
        return "欠損"
    mean = sum(values) / len(values)
    std = math.sqrt(sum((v - mean) ** 2 for v in values) / len(values))
    return f"{mean:.2f}±{std:.2f}"


def parse_input(raw: str) -> tuple[str, Path, str | None]:
    """`名前=DIR` または `名前=DIR@変種` を分解する。`:` は Windows のドライブ文字と衝突するので使わない。"""
    name, sep, rest = raw.partition("=")
    if not sep or not name or not rest:
        fail(f"--input は 名前=DIR[@変種]: {raw}")
    directory, at, variant = rest.rpartition("@") if "@" in rest else (rest, "", "")
    return name, Path(directory), (variant or None) if at else None


def load_games(root: Path, variant: str | None) -> list[dict]:
    """1局1ファイルの結果を読み、metadata を `_meta`、元パスを `_path` として添える。"""
    games_dir = root / "games" / variant if variant else root / "games"
    if not games_dir.is_dir():
        fail(f"{games_dir} が無い")
    games = []
    for path in sorted(games_dir.rglob("seed*.json")):
        data = json.loads(path.read_text(encoding="utf-8"))
        results = data.get("results")
        if not isinstance(results, list) or len(results) != 1:
            fail(f"{path}: results が1件ではない")
        game = results[0]
        if game.get("error"):
            fail(f"{path}: 対局エラー {game['error']}")
        game["_meta"] = data.get("metadata", {})
        game["_path"] = str(path)
        games.append(game)
    if not games:
        fail(f"{games_dir} に seed*.json が無い")
    return games


def subject_side(game: dict) -> int:
    """評価対象の陣営番号（1=先手, 2=後手）。subject が両側・どちらでもない局は停止。"""
    subject = game["_meta"].get("subject")
    if game["p1"] == game["p2"] or subject not in (game["p1"], game["p2"]):
        fail(f"{game['_path']}: subject={subject} の側が定まらない")
    return 1 if game["p1"] == subject else 2


def distance(grid: str, a: tuple[int, int], b: tuple[int, int]) -> int:
    """盤面距離。hex は odd-r（奇数行が右にずれる）オフセット座標をキューブ座標に直して測る。"""
    if grid != "hex":
        return abs(a[0] - b[0]) + abs(a[1] - b[1])

    def cube(x: int, y: int) -> tuple[int, int]:
        return x - (y - (y & 1)) // 2, y

    (q1, r1), (q2, r2) = cube(*a), cube(*b)
    dq, dr = q1 - q2, r1 - r2
    return max(abs(dq), abs(dr), abs(dq + dr))


class UnitClasses:
    """マスターデータからの兵種分類。

    - 地上直接戦闘: 地上の移動タイプで、最小射程1の武器を持つ
    - 運ぶ砲: 移動力1以下で、最小射程が2以上の武器だけを持つ（engine の is_ferried_gun と同じ考え方）
    - 間接: 最小射程が2以上の武器を持つ
    """

    AIR_OR_SEA = {"航空", "艦船"}

    def __init__(self, repo_root: Path):
        master = repo_root / "engine" / "src" / "resources" / "master_data"
        weapons = {}
        with (master / "weapon.csv").open(encoding="utf-8") as f:
            for row in csv.DictReader(f):
                if row.get("名前"):
                    weapons[row["名前"]] = int(row["射程min"])
        self.direct_ground: set[str] = set()
        self.ferried_gun: set[str] = set()
        self.indirect: set[str] = set()
        self.cost: dict[str, int] = {}
        with (master / "unit.csv").open(encoding="utf-8") as f:
            for row in csv.DictReader(f):
                name = row["名前"]
                self.cost[name] = int(row["コスト"])
                mins = [weapons[w] for w in (row["武器1"], row["武器2"]) if w and w in weapons]
                ground = row["移動タイプ"] not in self.AIR_OR_SEA
                if ground and any(m <= 1 for m in mins):
                    self.direct_ground.add(name)
                if any(m >= 2 for m in mins):
                    self.indirect.add(name)
                    if int(row["移動力"]) <= 1:
                        self.ferried_gun.add(name)


def find_repo_root(start: Path | None = None) -> Path:
    """カレントから上へ、engine/src/resources/master_data を持つディレクトリを探す。"""
    here = (start or Path.cwd()).resolve()
    for candidate in (here, *here.parents):
        if (candidate / "engine" / "src" / "resources" / "master_data" / "unit.csv").is_file():
            return candidate
    fail("リポジトリ直下（engine/src/resources/master_data がある所）から実行すること")
    raise AssertionError  # 到達しない
