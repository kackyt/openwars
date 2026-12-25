/// 人間の手番への助言（控えの盤面の上で V4 に考えさせる）。
pub mod advisor;
pub mod ai;
/// 決定的なハッシュ表（反復順をプロセス・スレッドに依存させない）。
pub mod collections;
pub mod components;
pub mod events;
pub mod resources;
pub mod serialize;
/// 対局セッション（命令の実行と AI の 1 手）。
pub mod session;
pub mod setup;
pub mod systems;

#[cfg(target_arch = "wasm32")]
pub mod wasm;
