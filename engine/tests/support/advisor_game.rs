//! 助言のテストで使う対局の組み立て。

use engine::ai::ai_version::{AiVersion, PlayerAiSettings};
use engine::components::PlayerId;
use engine::resources::GridTopology;
use engine::resources::master_data::MasterDataRegistry;
use engine::session::GameSession;

/// 両軍の AI の版を指定して、ヘックスの対局を始める。
pub fn session(map: &str, seed: u64, p1: AiVersion, p2: AiVersion) -> GameSession {
    let master = MasterDataRegistry::load().expect("マスターデータの読み込みに失敗");
    let mut session = GameSession::new(&master, map, GridTopology::Hex, Some(seed))
        .expect("セッション初期化に失敗");
    let mut settings = PlayerAiSettings::default();
    settings.set_version(PlayerId(1), p1);
    settings.set_version(PlayerId(2), p2);
    session.world_mut().insert_resource(settings);
    session
}
