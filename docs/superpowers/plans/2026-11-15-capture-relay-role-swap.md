# ステップ2 占領担当ペア交換 Implementation Plan

> **For agentic workers:** 既存未コミットツリーを保持してインラインTDD。実装後に今回差分だけの独立レビュー1回。

**Goal:** 健康なAがBの占領目標Qへ進み、BがAの占領対象Cを引き継ぐ実担当交換を試す。
**Spec:** ユーザーがステップ2の実装と比較実験を承認。まず両者とも正本Capture/Member・同一作戦owner・非輸送の占領任務へ限定。Aは満タンHP。Attack等の異種任務交換は含めない。
**Architecture:** 新mode `vacate_pair_role_swap`に独立した候補生成を置く。旧版の「占領速度短縮」条件は流用せず、CとQの推定完了時刻が両方非悪化・少なくとも片方改善するペアを選ぶ。所属はOperationLedgerの確定口で交換し、失効時は自分の変更だけ条件付き復元する。

## Global Constraints

既定/旧/guarded/same_goalを保持。日本語コメント/報告。重み付きスコア/新優先度/World clone/マップseed条件/コミットなし。before保持。

## 具体設計

- 選択済みAの現在地CのCaptureだけを置換。Bの元最良手はWaitのみで、別拠点Qの正本Capture/Member担当（両Squadは通常メンバー・輸送なし）。評価時目標と正本目標の不一致は棄却。
- Aは現在HP==最大HP。両方の既存移動/占領合法性・燃料・被弾増加なしを確認。Bは仮占有/仮snapshotでCに届くこと。
- レビューで未来地形ETAの総MP切上げ誤差・残燃料未反映を検出したため、初回試作はAが今手番Qへ合法移動しCaptureを始められるケースに限定する。遠いQへWaitで進む一般形は今回は対象外。
- 現手番をtick0とする。C完了tickはceil(C残/占領力)-1。元BはWaitなのでQの初回Captureは最速でも次手番、元Q完了の楽観的下限はmax(1,ceil(Q残/B力))。新Aは今Capture Qなのでceil(Q残/A力)-1。C/Qとも非悪化・片方strict改善を求める。これは固定HP・未来被弾なしの比較で実完了を保証しない。
- Aの退去先はQそのもの。B間は既存候補順。両者の現手番の燃料・地形・ZOCは既存の実到達判定で確認し、異なる目標の価値を足し合わせない。
- A/Bの正本bindingとrosterを交換してからAを発行。元/交換後bindingをResourceへ保存。B発行前に実A移動・行動完了・生存、B状態、同手番/所有/目標/binding/合法性を再検証。
- 不成立では元の担当に戻すが、外部再割当て済み/撃破済みEntityを巻き戻さない。移動/HP/拠点進捗は復元しない。B実適用後だけcompleted、終局時もSystemで観測。成功後は通常の次手番再編成を禁止・強制固定しない（保持状況を対局で観察する）。
- TRACEは候補C/Qの元/交代完了tick、旧/新Squad、発行/実完遂/破棄理由を記録。

## Review Focus

所属とroster二重化の不整合、失敗/死亡/外部再割当ての復元、C即完了・同HPペアの見落とし、AのCapture Q発行が単なるWaitにならないこと、終局時に架空の2手完遂を記録しないこと。

## Tasks

- [x] 実Capture Q→Capture Cと正本/roster交換のRED。低HP/改善なし/燃料不足を棄却、A未実行/B失効/外部再割当ての条件付き復元テスト。
- [x] OperationLedgerにCapture Member変更の一括検証・確定口を追加。role_swap候補・契約・結果System、入口/runtimeへ接続。
- [x] 単体/全体test・clippy・fmt、今回差分の独立レビュー1回、修正は再現RED→GREEN。
- [x] releaseを別名固定。map33/map40×seed1,3,4×baseline/same_goal/role_swapの18局、jobs8、hex、上限60、V4後攻対V200、各条件1局で停止。
- [x] 旧制御一致・担当交換/維持・両目標所有化・+5/+10のA/B状態・完走を分離して報告。

## 結果

全体1289 passed/0 failed/19 ignored、Clippy/fmt/release成功。レビュー3件は燃料/診断RED→GREENと現手番Q着手への限定で解消。18局全て通常勝利、旧制御12/12の全行動列・盤面一致。平均決着は基準/Step1/Step2全て51.0T（Step2は2短縮/3遅延/1同じ）。17採用/17実完遂/破棄0、全17件で両目標を翌ラウンドまでに所有化。初回6条件のC非遅延、Qは5件短縮/1件同じ。Q完了は初期A16件、次の明示的リレーのB1件。+5/+10で両目標完了後の通常再配備は失敗としない。1件に所有化直前の通常目標変更があるがAが元Qを完了。ペア外の第三者が基準で同時にQを占領するため、ペア評価上の改善が全体に追加利益を生まない例も確認。部分集合で前方リレー機構は成立、戦略改善は未立証。18局で停止し追加調整・コミットなし。詳細は台帳と.tmp/situational/vacate_pair_07_role_swap/。
