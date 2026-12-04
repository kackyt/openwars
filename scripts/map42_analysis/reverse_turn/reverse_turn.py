# 廃止: このスクリプトは購入列の強制（OPENWARS_FORCED_PURCHASES）と削除済みの試験スイッチに依存していた。実験フラグ一本化で engine 側が無くなったため動かない。必要ならコミット履歴（一本化の直前）から読む。
raise SystemExit("廃止: OPENWARS_FORCED_PURCHASES と試験スイッチは engine から削除済み。scripts/map42_analysis/README.md を参照")
"""map_42 後攻（P2）の逆順1手番比較を、人間ログ1つから再現する（診断用）。

人間戦の各手番の P2 開始盤面を置き、(a) 人間がその手番に出した命令を seed だけ替えて再生した結果と、
(b) V4 の各試験版に同じ盤面から1手番だけ指させた結果を、seed 1〜12 の分布で比べる。
乱数（ダメージの上乗せ 0〜10）を含む1局だけの結果では判断の良し悪しを比べない。

入力は人間ログ `battle_map42_v200_vs_human.jsonl` だけ（Google ドライブ `openwars/map_42/` にある。
リポジトリには置かない）。購入列と P2 開始盤面はこのスクリプトが人間ログから作る。

使い方（リポジトリ直下、Windows/Linux 共通）:
    python -X utf8 scripts/map42_analysis/reverse_turn/reverse_turn.py all --human-log <人間ログ> --work <作業ディレクトリ>
個別に実行する場合:
    ... prepare  --human-log LOG --work DIR          # p2start.json と purchases.json を作る
    ... human    --human-log LOG --work DIR          # 人間の命令の再生
    ... v4       --work DIR --variant ivkA           # V4 の試験版（--trace で判断ログも保存）
    ... table    --human-log LOG --work DIR --variants off,sk,ivkA
    ... survivors --work DIR --variants off,ivkA --turns 8,7
オプション: --turns 14,13,...（既定 14〜5）、--seeds 1-12（既定）、--cargo-offline（cargo に --offline を付ける）。
"""
import argparse
import collections
import json
import os
import statistics as st
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

# V4 の全試験版に共通する、当時の基準の試験スイッチ（map_42 の人間比較で使ってきた組）
BASE_SWITCHES = {
    "OPENWARS_V4_CAPTURE_COMPLETION_FIRST": "1",
    "OPENWARS_UNIFIED_PRODUCTION": "1",
    "OPENWARS_V4_FORCE_LINE_HOLD": "1",
    "OPENWARS_PRODUCTION_BLOCK_TRIAL": "1",
    "OPENWARS_V4_HOLD_HOME_CAPTURES_ONLY": "1",
    "OPENWARS_V4_CAPTURE_NEAREST_FRONT_FIRST": "1",
    "OPENWARS_V4_KEY_TERRAIN_PLAN": "1",
    "OPENWARS_FORCED_PLAYER": "2",
}

# 試験版ごとに BASE_SWITCHES へ足すスイッチ（すべて既定オフ）
VARIANTS = {
    "off": {},
    "follow_up": {"OPENWARS_V4_FOLLOW_UP_ORDER": "1"},
    "sk": {"OPENWARS_V4_SURE_KILL": "1"},
    "skA": {"OPENWARS_V4_SURE_KILL": "1", "OPENWARS_V4_LINE_ENTRY_SURE_KILL": "1"},
    "skB": {"OPENWARS_V4_SURE_KILL": "1", "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1"},
    "skc": {"OPENWARS_V4_SURE_KILL": "1", "OPENWARS_V4_SURE_KILL_COUNTER": "1"},
    "iv": {"OPENWARS_V4_SURE_KILL": "1", "OPENWARS_V4_INDIRECT_VALUE": "1"},
    "ivk": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
    },
    "ivkA": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_LINE_ENTRY_SURE_KILL": "1",
    },
    # ivk＋入線を射撃と確定撃破の層の後へ回す（入線時の確定撃破を含む）
    "ivkB": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
    },
    # ivkB＋陣地線の交代（弱った保持役を陣地線上の味方へ合流させ、仕事のない歩兵を入れる）
    "ivkBR": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
    },
    # ivkBR＋間接射撃の撃破成立を期待値で判定する
    "ivkBRe": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
    },
    # ivkBRe＋陣地線は空けたら敵が入れるマスだけを守る
    "ivkBReN": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
    },
    # ivkBReN＋押し上げの局面をやめ、部隊ごとに安全な前のマスへ出る
    "ivkBReS": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
    },
    # ivkBReS＋確定撃破は占領できない部隊に任せ、占領できる部隊は敵の生産拠点へ
    "ivkBReSK": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_SURE_KILL_KEEP_CAPTURERS": "1",
    },
    # ivkBReS＋守るべきマスを作っている敵を占領できない部隊で先に倒す
    "ivkBReSC": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
    },
    # ivkBReSC＋敵の生産拠点での占領を上の段に
    "ivkBReSCP": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
    },
    # ivkBReSCP＋占領中の敵は陣地線へ来ないとみなす
    "ivkBReSCPc": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
    },
    # ivkBReSCPc＋占領の開始を急ぎの陣地線より上の段に
    "ivkBReSCPcL": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
    },
    "ivkBReSCPcLS": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
    },
    "ivkBReSCPcLST": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
    },
    "ivkBReSCPcLST_p": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_INDIRECT_PAIR_KILL": "1",
    },
    "ivkBReSCPcLST_all": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
        "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
        "OPENWARS_V4_INDIRECT_PAIR_KILL": "1",
    },
    "ivkBReSCPcLST_cp": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
        "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
    },
    "ivkBReSCPcLST_cpR": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
        "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
        "OPENWARS_V4_PRODUCTION_BEFORE_REPAIR": "1",
    },
    "ivkBReSCPcLST_cpRW": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
        "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
        "OPENWARS_V4_PRODUCTION_BEFORE_REPAIR": "1",
        "OPENWARS_V4_NO_WAIT_ON_PRODUCTION": "1",
    },
    # cpRW＋侵入口を塞ぐ（待機する元気な部隊で、敵が入れる自軍の拠点の隣の空きマスを塞ぐ）
    "ivkBReSCPcLST_cpRWP": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
        "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
        "OPENWARS_V4_PRODUCTION_BEFORE_REPAIR": "1",
        "OPENWARS_V4_NO_WAIT_ON_PRODUCTION": "1",
        "OPENWARS_V4_PLUG_ENTRY": "1",
    },
    # 対照: cpRWP＋森の守り役を生き延びさせる（続き4・5 の HOLDER_SURVIVAL）
    "ivkBReSCPcLST_cpRWPH": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
        "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
        "OPENWARS_V4_PRODUCTION_BEFORE_REPAIR": "1",
        "OPENWARS_V4_NO_WAIT_ON_PRODUCTION": "1",
        "OPENWARS_V4_PLUG_ENTRY": "1",
        "OPENWARS_V4_HOLDER_SURVIVAL": "1",
    },
    # 対照: cpRWP から「撃破が成立する射撃を価値より先に選ぶ」（KILLS_FIRST・KILLS_EXPECTED）を外す
    "ivkBReSCPcLST_cpRWP_nokf": {
        k: v
        for k, v in {
            "OPENWARS_V4_SURE_KILL": "1",
            "OPENWARS_V4_INDIRECT_VALUE": "1",
            "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
            "OPENWARS_V4_LINE_RELIEF": "1",
            "OPENWARS_V4_LINE_NEED": "1",
            "OPENWARS_V4_SAFE_ADVANCE": "1",
            "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
            "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
            "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
            "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
            "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
            "OPENWARS_V4_MEANINGFUL_TIES": "1",
            "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
            "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
            "OPENWARS_V4_PRODUCTION_BEFORE_REPAIR": "1",
            "OPENWARS_V4_NO_WAIT_ON_PRODUCTION": "1",
            "OPENWARS_V4_PLUG_ENTRY": "1",
        }.items()
    },
    # cpRWP＋領土外の低価値とどめを候補から外す（倒すことで増える自軍の予測損失価値 > 倒す敵の価値）
    "ivkBReSCPcLST_cpRWPS": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
        "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
        "OPENWARS_V4_PRODUCTION_BEFORE_REPAIR": "1",
        "OPENWARS_V4_NO_WAIT_ON_PRODUCTION": "1",
        "OPENWARS_V4_PLUG_ENTRY": "1",
        "OPENWARS_V4_SAFE_SURE_KILL": "1",
    },
    # cpRWP＋倒すと自軍の予測損失が増える確定撃破はしない（弱った敵にマスを塞がせたままにする）
    "ivkBReSCPcLST_cpRWPB": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
        "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
        "OPENWARS_V4_PRODUCTION_BEFORE_REPAIR": "1",
        "OPENWARS_V4_NO_WAIT_ON_PRODUCTION": "1",
        "OPENWARS_V4_PLUG_ENTRY": "1",
        "OPENWARS_V4_SPARE_BLOCKERS": "1",
    },
    # 対照試験（診断）: cpRWP＋森の自軍の隣の HP30 以下の敵にとどめを刺さない
    "ivkBReSCPcLST_cpRWPs": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
        "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
        "OPENWARS_V4_PRODUCTION_BEFORE_REPAIR": "1",
        "OPENWARS_V4_NO_WAIT_ON_PRODUCTION": "1",
        "OPENWARS_V4_PLUG_ENTRY": "1",
        "OPENWARS_DIAG_SPARE_CRIPPLES": "1",
    },
    "ivkBReSCPcLST_cpH": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
        "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
        "OPENWARS_V4_HOLDER_SURVIVAL": "1",
    },
    # 試験（1ターンあたり期待交換価値による標的選択）: cpRWP＋VALUE_PER_TURN
    "ivkBReSCPcLST_cpRWP_VPT": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
        "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
        "OPENWARS_V4_PRODUCTION_BEFORE_REPAIR": "1",
        "OPENWARS_V4_NO_WAIT_ON_PRODUCTION": "1",
        "OPENWARS_V4_PLUG_ENTRY": "1",
        "OPENWARS_V4_VALUE_PER_TURN": "1",
    },
    # VPT＋航空部隊は自陣側の敵も価値で比べる
    "ivkBReSCPcLST_cpRWP_VPTA": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
        "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
        "OPENWARS_V4_PRODUCTION_BEFORE_REPAIR": "1",
        "OPENWARS_V4_NO_WAIT_ON_PRODUCTION": "1",
        "OPENWARS_V4_PLUG_ENTRY": "1",
        "OPENWARS_V4_VALUE_PER_TURN": "1",
        "OPENWARS_V4_AIR_VPT_IN_TERRITORY": "1",
    },
    # VPTA＋航空部隊は次の手番に目標を撃てるマスへ近づく
    "ivkBReSCPcLST_cpRWP_VPTB": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
        "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
        "OPENWARS_V4_PRODUCTION_BEFORE_REPAIR": "1",
        "OPENWARS_V4_NO_WAIT_ON_PRODUCTION": "1",
        "OPENWARS_V4_PLUG_ENTRY": "1",
        "OPENWARS_V4_VALUE_PER_TURN": "1",
        "OPENWARS_V4_AIR_VPT_IN_TERRITORY": "1",
        "OPENWARS_V4_AIR_STRIKE_APPROACH": "1",
    },
    # VPTB＋自軍の航空部隊を撃てる敵（対空）を撃つ価値を上げる
    "ivkBReSCPcLST_cpRWP_VPTC": {
        "OPENWARS_V4_SURE_KILL": "1",
        "OPENWARS_V4_INDIRECT_VALUE": "1",
        "OPENWARS_V4_INDIRECT_KILLS_FIRST": "1",
        "OPENWARS_V4_INDIRECT_KILLS_EXPECTED": "1",
        "OPENWARS_V4_LINE_ENTRY_AFTER_FIRE": "1",
        "OPENWARS_V4_LINE_RELIEF": "1",
        "OPENWARS_V4_LINE_NEED": "1",
        "OPENWARS_V4_SAFE_ADVANCE": "1",
        "OPENWARS_V4_CLEAR_FOR_CAPTURERS": "1",
        "OPENWARS_V4_CAPTURE_PRODUCTION_FIRST": "1",
        "OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING": "1",
        "OPENWARS_V4_CAPTURE_BEFORE_LINE": "1",
        "OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES": "1",
        "OPENWARS_V4_MEANINGFUL_TIES": "1",
        "OPENWARS_V4_CAPTURE_CONTESTED_FIRST": "1",
        "OPENWARS_V4_PRODUCTION_FACILITY_RELIEF": "1",
        "OPENWARS_V4_PRODUCTION_BEFORE_REPAIR": "1",
        "OPENWARS_V4_NO_WAIT_ON_PRODUCTION": "1",
        "OPENWARS_V4_PLUG_ENTRY": "1",
        "OPENWARS_V4_VALUE_PER_TURN": "1",
        "OPENWARS_V4_AIR_VPT_IN_TERRITORY": "1",
        "OPENWARS_V4_AIR_STRIKE_APPROACH": "1",
        "OPENWARS_V4_PROTECT_AIR": "1",
    },
}

# cpRWP＋自陣の奥に入った敵を、倒せなくても交換が得なら削る（確定撃破の後、入線の前）
VARIANTS["ivkBReSCPcLST_cpRWPI"] = {**VARIANTS["ivkBReSCPcLST_cpRWP"], "OPENWARS_V4_CHIP_INTRUDER": "1"}
# VPTA＋安全な航空アプローチ（実到達ベースの脅威計算・撃墜価格評価・近づき時の2手収支チェック）
VARIANTS["ivkBReSCPcLST_cpRWP_VPTA_SA"] = {
    **VARIANTS["ivkBReSCPcLST_cpRWP_VPTA"],
    "OPENWARS_V4_AIR_STRIKE_SAFE_APPROACH": "1",
}
# VPTA_SA＋多ターン安全迂回と陸/間接部隊によるZOC排除連携
VARIANTS["ivkBReSCPcLST_cpRWP_VPTA_SA_C"] = {
    **VARIANTS["ivkBReSCPcLST_cpRWP_VPTA_SA"],
    "OPENWARS_V4_AIR_CORRIDOR_COOP": "1",
}
TRACE_SWITCHES = {
    "OPENWARS_TRACE_SURE_KILL": "1",
    "OPENWARS_TRACE_SOFTENING": "1",
    "OPENWARS_TRACE_INDIRECT_VALUE": "1",
    "OPENWARS_TRACE_FOLLOW_UP": "1",
    "OPENWARS_TRACE_LINE_RELIEF": "1",
    "OPENWARS_TRACE_LINE_ENTRY": "1",
    "OPENWARS_TRACE_KEY_TERRAIN": "1",
    "OPENWARS_TRACE_INDIRECT": "1",
    "OPENWARS_TRACE_CLEAR_BLOCKERS": "1",
    "OPENWARS_TRACE_CHIP_INTRUDER": "1",
    "OPENWARS_TRACE_LINE_JOBS": "1",
    "OPENWARS_TRACE_ACTION_SOURCE": "1",
}


def parse_list(text):
    out = []
    for part in text.split(","):
        if "-" in part:
            a, b = part.split("-")
            step = 1 if int(a) <= int(b) else -1
            out.extend(range(int(a), int(b) + step, step))
        else:
            out.append(int(part))
    return out


def clean_env(extra):
    """前の実行の試験スイッチを残さない（OPENWARS_* をすべて消してから設定する）。"""
    env = {k: v for k, v in os.environ.items() if not k.startswith("OPENWARS_") and not k.startswith("PROBE_")}
    env.update(extra)
    return env


def cargo(test_name, env, offline):
    cmd = ["cargo", "test"] + (["--offline"] if offline else []) + [
        "--release", "-p", "engine", "--test", "v4_turn_probe", "--",
        "--ignored", "--nocapture", "--exact", test_name,
    ]
    result = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True, text=True, encoding="utf-8", errors="replace")
    if result.returncode != 0:
        sys.exit(f"cargo test 失敗 ({test_name}):\n{result.stderr[-3000:]}")
    return result.stdout.splitlines() + result.stderr.splitlines()


def cmd_prepare(args):
    work = Path(args.work)
    work.mkdir(parents=True, exist_ok=True)
    subprocess.run(
        [sys.executable, "-X", "utf8", str(HERE.parent / "human_p2start.py"), args.human_log, str(work / "p2start.json")],
        check=True,
    )
    # 購入列: P2 の UnitProduced を手番ごとに並べる。生産のない手番も空の列として持つ
    purchases = collections.defaultdict(list)
    turns = set()
    for line in open(args.human_log, encoding="utf-8"):
        event = json.loads(line)
        if event.get("player") != 2:
            continue
        turns.add(event["turn"])
        if event["event"] == "UnitProduced":
            purchases[event["turn"]].append([event["x"], event["y"], event["unit_type"]])
    out = {str(t): purchases.get(t, []) for t in sorted(turns)}
    json.dump(out, open(work / "purchases.json", "w", encoding="utf-8"))
    print("purchases.json:", len(out), "手番")


def cmd_human(args):
    work = Path(args.work)
    out = work / "human-replay"
    out.mkdir(parents=True, exist_ok=True)
    for t in parse_list(args.turns):
        for s in parse_list(args.seeds):
            env = clean_env({
                "PROBE_LOG": str((work / "p2start.json").resolve()),
                "HUMAN_LOG": str(Path(args.human_log).resolve()),
                "PROBE_TURN": str(t),
                "PROBE_SEED": str(s),
            })
            lines = cargo("human_turn_replay::human_turn_replay", env, args.cargo_offline)
            row = next(line[len("HUMAN_REPLAY "):] for line in lines if line.startswith("HUMAN_REPLAY "))
            (out / f"t{t}-s{s}.json").write_text(row, encoding="utf-8")
        print("human T", t)


def cmd_v4(args):
    work = Path(args.work)
    # 対照試験（--force）は別の名前（--name）で保存する
    out = work / "runs" / (args.name or (args.variant + ("-o" if args.order else "")))
    out.mkdir(parents=True, exist_ok=True)
    switches = dict(BASE_SWITCHES)
    switches.update(VARIANTS[args.variant])
    switches["OPENWARS_FORCED_PURCHASES"] = str((work / "purchases.json").resolve())
    if args.trace:
        switches.update(TRACE_SWITCHES)
    for t in parse_list(args.turns):
        for s in parse_list(args.seeds):
            env = clean_env(dict(switches, PROBE_LOG=str((work / "p2start.json").resolve()),
                                 PROBE_WARMUP="0", PROBE_TURN=str(t), PROBE_SEED=str(s)))
            if args.force:
                env["PROBE_FORCE"] = args.force
            if args.order:
                env["PROBE_ORDER"] = str(s)
            # 診断: 呼び出し元の PROBE_SHIFT（部隊の番号だけをずらす）はそのまま渡す
            if os.environ.get("PROBE_SHIFT"):
                env["PROBE_SHIFT"] = os.environ["PROBE_SHIFT"]
            lines = cargo("v4_turn_probe", env, args.cargo_offline)
            row = next(line[len("PROBE "):] for line in lines if line.startswith("PROBE "))
            (out / f"t{t}-s{s}.json").write_text(row, encoding="utf-8")
            if args.trace:
                (out / f"t{t}-s{s}-trace.txt").write_text(
                    "\n".join(line for line in lines if line.startswith("TRACE_")), encoding="utf-8")
        print(args.variant, "T", t)


def load_runs(work, variant, t, seeds):
    return [json.loads((Path(work) / "runs" / variant / f"t{t}-s{s}.json").read_text(encoding="utf-8")) for s in seeds]


def load_human(work, t, seeds):
    return [json.loads((Path(work) / "human-replay" / f"t{t}-s{s}.json").read_text(encoding="utf-8")) for s in seeds]


def cmd_table(args):
    import breakthrough as b

    forest = {k for k, v in b.terrain.items() if v == "森"}
    seeds = parse_list(args.seeds)
    turns = parse_list(args.turns)
    names = args.variants.split(",")
    print("手番後の敵残存（seed 平均）。human = 人間の命令を seed だけ替えて再生した値")
    print("T    human " + " ".join(f"{n:>7}" for n in names))
    total = collections.Counter()
    for t in turns:
        human = st.mean(r["enemies_after"] for r in load_human(args.work, t, seeds))
        values = [st.mean(r["enemies_after"] for r in load_runs(args.work, n, t, seeds)) for n in names]
        for n, v in zip(names, values):
            total[n] += v - human
        print(f"T{t:<3} {human:6.2f} " + " ".join(f"{v:7.2f}" for v in values))
    print("人間との差の合計（負なら人間より良い）: " + " ".join(f"{n}={total[n]:+.2f}" for n in names))
    print("手番後の自軍: HP合計 / HP50未満の数 / 森の数、思考時間の中央値 ms")
    for t in turns:
        row = f"T{t:<3}"
        for n in names:
            rs = load_runs(args.work, n, t, seeds)
            own = [[u for u in r["units_after"] if u[0] == 2] for r in rs]
            hp = st.mean(sum(u[4] for u in o) for o in own)
            weak = st.mean(sum(1 for u in o if u[4] < 50) for o in own)
            wood = st.mean(sum(1 for u in o if (u[2], u[3]) in forest) for o in own)
            ms = st.median(r["thinking_ms"] for r in rs)
            row += f" | {n} {hp:.0f}/{weak:.2f}/{wood:.2f} {ms:.0f}ms"
        print(row)


def cmd_survivors(args):
    seeds = parse_list(args.seeds)
    history = json.loads((Path(args.work) / "p2start.json").read_text(encoding="utf-8"))["results"][0]["strategic_history"]
    boards = {x["turn"]: x for x in history}
    names = args.variants.split(",")
    for t in parse_list(args.turns):
        start = [u for u in boards[t]["units"] if u["player_id"] == 1]
        counts = {"human": collections.Counter()}
        for r in load_human(args.work, t, seeds):
            dead = {tuple(h["pos"]) for a in r["actions"] for h in a.get("hit", []) if h["hp"][1] == 0}
            for u in start:
                if (u["x"], u["y"]) not in dead:
                    counts["human"][(u["x"], u["y"], u["unit_type"], u["hp"])] += 1
        for n in names:
            counts[n] = collections.Counter()
            for r in load_runs(args.work, n, t, seeds):
                alive = {(u[2], u[3]) for u in r["units_after"] if u[0] == 1}
                for u in start:
                    if (u["x"], u["y"]) in alive:
                        counts[n][(u["x"], u["y"], u["unit_type"], u["hp"])] += 1
        print(f"T{t}: 敵ごとの生存数（{len(seeds)} seed 中、差のある敵だけ） human / " + " / ".join(names))
        keys = set().union(*counts.values())
        for k in sorted(keys):
            v = [counts["human"][k]] + [counts[n][k] for n in names]
            if len(set(v)) > 1:
                print("  ", k, v)


def cmd_all(args):
    cmd_prepare(args)
    cmd_human(args)
    for n in args.variants.split(","):
        args.variant = n
        cmd_v4(args)
    cmd_table(args)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="command", required=True)
    for name in ("prepare", "human", "v4", "table", "survivors", "all"):
        p = sub.add_parser(name)
        p.add_argument("--work", required=True, help="出力先の作業ディレクトリ")
        p.add_argument("--human-log", help="人間ログ battle_map42_v200_vs_human.jsonl")
        p.add_argument("--turns", default="14-5")
        p.add_argument("--seeds", default="1-12")
        p.add_argument("--cargo-offline", action="store_true")
        p.add_argument("--variant", choices=sorted(VARIANTS))
        p.add_argument("--variants", default="off,sk,skA,iv,ivk,ivkA,skc")
        p.add_argument("--trace", action="store_true")
        p.add_argument("--force", default="", help="対照試験: V4 の前に出す命令（例 3,5>3,5@6,8;5,5>5,7@6,8）")
        p.add_argument("--name", default="", help="--force の結果を保存する名前（runs/<名前>）")
        p.add_argument("--order", action="store_true",
                       help="seed ごとに部隊を置く順（Entity の番号）も替える（PROBE_ORDER=seed）。既定の保存名は <版>-o")
    args = parser.parse_args()
    if args.command in ("prepare", "human", "all") and not args.human_log:
        parser.error("--human-log が必要")
    if args.command == "v4" and not args.variant:
        parser.error("--variant が必要")
    {"prepare": cmd_prepare, "human": cmd_human, "v4": cmd_v4, "table": cmd_table,
     "survivors": cmd_survivors, "all": cmd_all}[args.command](args)


if __name__ == "__main__":
    main()
