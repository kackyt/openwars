"""途中の盤面から攻勢の候補を比較し、結果を JSON に書き出す。"""

import argparse
import os
import subprocess
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    # Rust 側と同じ環境変数を使い、指定した引数だけを上書きする。
    for name in ("log", "map", "from", "player", "turns", "out", "plans"):
        key = f"ASSAULT_{name.upper()}"
        parser.add_argument(
            f"--{name}",
            dest=key,
            default=os.environ.get(key),
            required=name != "plans" and key not in os.environ,
            help=f"{key} を指定",
        )
    parser.add_argument("--bin", type=Path, help="ビルド済みの実行ファイル")
    args = vars(parser.parse_args())
    binary = args.pop("bin")
    # リポジトリ外からの起動でも、相対パスは呼び出し元を基準にする。
    for key in ("ASSAULT_LOG", "ASSAULT_OUT"):
        args[key] = str(Path(args[key]).resolve())
    if binary:
        command = [str(binary.resolve())]
    else:
        command = [
            "cargo",
            "run",
            "--release",
            "-p",
            "engine",
            "--features",
            "ai-probes",
            "--example",
            "assault_probe_scenarios",
        ]
    env = os.environ.copy()
    env.update({key: value for key, value in args.items() if value is not None})
    return subprocess.run(command, cwd=REPO_ROOT, env=env, check=False).returncode


if __name__ == "__main__":
    raise SystemExit(main())
