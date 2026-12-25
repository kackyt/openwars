//! AI候補を入力順のまま評価する、native/WASM共通の実行基盤。
//!
//! nativeではRayonで独立候補を並列評価する。WASMではthreadを要求せず同じAPIを
//! 直列実行する。どちらも結果順を入力順に固定し、同点時のAI判断を変えない。

/// 入力順を維持したまま、互いに独立な要素を評価する。
pub(crate) fn map_ordered<T, R, F>(items: Vec<T>, evaluate: F) -> Vec<R>
where
    T: Send,
    R: Send,
    F: Fn(T) -> R + Sync + Send,
{
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;

        // 小さい列はthread poolへ渡す固定費の方が大きい。島が1つだけのmapや
        // beam初段では直列のままにし、十分な独立候補がある場合だけ並列化する。
        if items.len() < 4 {
            return items.into_iter().map(evaluate).collect();
        }
        // 実装経路はスレッドローカルなので、ワーカーへ呼び出し元の経路を引き継ぐ。
        let path = crate::ai::code_path::current();
        items
            .into_par_iter()
            .map(|item| {
                let _code_path = crate::ai::code_path::enter(path);
                evaluate(item)
            })
            .collect()
    }

    #[cfg(target_arch = "wasm32")]
    {
        items.into_iter().map(evaluate).collect()
    }
}

/// 入力順を維持しつつ、ワーカーごとの再利用可能な作業領域（`init`）で独立要素を評価する。
/// ビーム探索のように多数の候補で同じバッファを使い回す場面で、候補ごとの heap 確保を避ける。
pub(crate) fn map_ordered_with_init<T, R, S, I, F>(items: Vec<T>, init: I, evaluate: F) -> Vec<R>
where
    T: Send,
    R: Send,
    I: Fn() -> S + Sync + Send,
    F: Fn(&mut S, T) -> R + Sync + Send,
{
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;

        if items.len() < 4 {
            let mut state = init();
            return items
                .into_iter()
                .map(|item| evaluate(&mut state, item))
                .collect();
        }
        // 実装経路はスレッドローカルなので、ワーカーへ呼び出し元の経路を引き継ぐ。
        let path = crate::ai::code_path::current();
        items
            .into_par_iter()
            .map_init(init, |state, item| {
                let _code_path = crate::ai::code_path::enter(path);
                evaluate(state, item)
            })
            .collect()
    }

    #[cfg(target_arch = "wasm32")]
    {
        let mut state = init();
        items
            .into_iter()
            .map(|item| evaluate(&mut state, item))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_map_preserves_input_order() {
        let actual = map_ordered(vec![3_u32, 1, 4, 2], |value| value * value);

        assert_eq!(actual, vec![9, 1, 16, 4]);
    }

    #[test]
    fn ordered_map_with_init_preserves_input_order() {
        let actual = map_ordered_with_init(
            vec![5_u32, 2, 7, 1, 9, 3],
            || 0_u32,
            |buf, value| {
                *buf = value * value;
                *buf
            },
        );

        assert_eq!(actual, vec![25, 4, 49, 1, 81, 9]);
    }
}
