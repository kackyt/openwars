"""run_matchup_sweep を、手番開始盤面と P2 各ユニットの到達可能マスを記録する版で動かす（診断用・リポジトリは変更しない）。"""
import sys, types, pathlib
REPO = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "scripts"))
import scripts  # noqa
src = (REPO / "scripts/eval_matchup.py").read_text(encoding="utf-8")
anchor = '                "actions": [str(action) for action in actions],\n'
assert anchor in src
inject = anchor + (
    '                "start_units": state.get("units", []),\n'
    '                "start_properties": state.get("properties", []),\n'
    '                "reach": _rec_reach,\n'
)
src = src.replace(anchor, inject, 1)
# AI 手番の直前に、P2 の各ユニットの到達可能マスを取得する（ラウンド 8〜13 のみ）
anchor2 = '        ai_result = tool("simulate_ai_turn")\n'
assert anchor2 in src
pre = (
    '        _rec_reach = {}\n'
    '        if current_player == 2 and 8 <= turn <= 13:\n'
    '            for _u in state.get("units", []):\n'
    '                if _u.get("player_id") == 2:\n'
    '                    _r = tool("get_reachable_tiles", {"unit_id": _u["unit_id"]})\n'
    '                    _rec_reach[str(_u["unit_id"])] = _r\n'
)
src = src.replace(anchor2, pre + anchor2, 1)
mod = types.ModuleType("scripts.eval_matchup")
mod.__file__ = str(REPO / "scripts/eval_matchup.py")
mod.__package__ = "scripts"
sys.modules["scripts.eval_matchup"] = mod
sys.modules["eval_matchup"] = mod
exec(compile(src, mod.__file__, "exec"), mod.__dict__)
import runpy
sys.argv[0] = str(REPO / "scripts/run_matchup_sweep.py")
runpy.run_path(sys.argv[0], run_name="__main__")
