//! 「倒されそう」の予測が、実際の対局でどれだけ当たるかの計測。
//!
//! 時間がかかるので、普段のテストでは実行しない。
//! `cargo test -p engine --release --test advisor_threat_accuracy -- --ignored --nocapture`

#[path = "support/advisor_game.rs"]
mod advisor_game;

use advisor_game::{active, session};
use bevy_ecs::prelude::Entity;
use engine::ai::ai_version::AiVersion;
use engine::collections::HashSet;
use engine::components::{Faction, PlayerId, Transporting, UnitStats};
use engine::resources::MatchState;
use engine::session::GameSession;
use engine::session::command::{GameCommand, discard_pending_commands, pending_commands};

const TURNS: u32 = 20;

/// 予測と実際の数。
#[derive(Default, Clone, Copy, Debug)]
struct Tally {
    units: u32,
    predicted: u32,
    destroyed: u32,
    hits: u32,
}

impl Tally {
    fn add(&mut self, other: Self) {
        self.units += other.units;
        self.predicted += other.predicted;
        self.destroyed += other.destroyed;
        self.hits += other.hits;
    }

    /// 倒されそうとした部隊のうち、実際に倒された割合
    fn precision(&self) -> f64 {
        f64::from(self.hits) / f64::from(self.predicted)
    }

    /// 実際に倒された部隊のうち、倒されそうとしていた割合
    fn recall(&self) -> f64 {
        f64::from(self.hits) / f64::from(self.destroyed)
    }
}

/// 手番を終える直前の予測。次の相手の手番が終わったときに答え合わせをする。
struct Forecast {
    units: HashSet<Entity>,
    predicted: HashSet<Entity>,
    destroyed: HashSet<Entity>,
}

impl Forecast {
    fn read(game: &mut GameSession, player: PlayerId) -> Self {
        // 搭載中の部隊は攻撃の対象にならないので数えない
        let units = game
            .world()
            .iter_entities()
            .filter(|e| e.contains::<UnitStats>() && !e.contains::<Transporting>())
            .filter(|e| e.get::<Faction>().is_some_and(|f| f.0 == player))
            .map(|e| e.id())
            .collect();
        let (real, advisor) = game.advisor_mut();
        let predicted = advisor
            .analyze(real)
            .expect("分析できない")
            .unit_threats
            .iter()
            .filter(|threat| threat.predicted_loss)
            .map(|threat| threat.unit.0)
            .collect();
        Self {
            units,
            predicted,
            destroyed: HashSet::default(),
        }
    }

    fn tally(&self) -> Tally {
        Tally {
            units: self.units.len() as u32,
            predicted: self.predicted.len() as u32,
            destroyed: self.destroyed.len() as u32,
            hits: self.predicted.intersection(&self.destroyed).count() as u32,
        }
    }
}

/// V4 同士の 1 局で、手番ごとの予測と実際の撃破を比べる。
fn measure(map: &str, seed: u64) -> Tally {
    let mut game = session(map, seed, AiVersion::V4, AiVersion::V4);
    let mut total = Tally::default();
    let mut pending: Option<Forecast> = None;
    loop {
        let state = game.world().resource::<MatchState>();
        if state.current_turn_number.0 > TURNS || state.game_over.is_some() {
            break;
        }
        let player = active(&game);
        engine::ai::execute_ai_turn(game.world_mut(), player);
        let commands = pending_commands(game.world());
        discard_pending_commands(game.world_mut());
        if commands.contains(&GameCommand::NextPhase) {
            // 相手の予測の答え合わせをしてから、自分の予測を立てる
            if let Some(forecast) = pending.take() {
                total.add(forecast.tally());
            }
            pending = Some(Forecast::read(&mut game, player));
        }
        let outcome = game.submit(&commands);
        if let Some(forecast) = &mut pending {
            let lost = outcome.destroyed.into_iter();
            forecast
                .destroyed
                .extend(lost.filter(|unit| forecast.units.contains(unit)));
        }
    }
    // 決着で終わった最後の手番の撃破も数える
    if let Some(forecast) = pending
        && !forecast.destroyed.is_empty()
    {
        total.add(forecast.tally());
    }
    total
}

#[test]
#[ignore = "計測用。release で実行する"]
fn threat_forecast_accuracy() {
    let games = [
        ("map_1", 1),
        ("map_1", 2),
        ("map_2", 1),
        ("map_2", 2),
        ("map_3", 1),
        ("map_3", 2),
        ("map_5", 1),
        ("map_6", 1),
    ];
    let mut total = Tally::default();
    let results = std::thread::scope(|scope| {
        let running = games.map(|(map, seed)| scope.spawn(move || measure(map, seed)));
        running.map(|game| game.join().expect("対局が失敗した"))
    });
    for ((map, seed), tally) in games.into_iter().zip(results) {
        println!("{map} seed {seed}: {tally:?}");
        total.add(tally);
    }
    let (precision, recall) = (total.precision(), total.recall());
    println!("合計: {total:?}");
    println!("的中率 {precision:.3}  予測できた割合 {recall:.3}");
    assert!(precision >= 0.50, "倒されそうの的中率 {precision}");
    assert!(recall >= 0.65, "撃破を予測できた割合 {recall}");
}
