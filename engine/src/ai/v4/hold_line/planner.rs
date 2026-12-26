//! 地形で決まった陣地線の端点（対局開始時の首都・工場）を保存し、陣地線を引く。

use super::terrain::{TerrainLine, select_terrain_line};
use crate::ai::tactics::board::TacticalBoard;
use crate::collections::HashMap;
use crate::components::{GridPosition, PlayerId, Property};
use crate::resources::{Map, Terrain, master_data::MasterDataRegistry};
use bevy_ecs::prelude::*;
use std::sync::OnceLock;

/// 地形選定の端点を対局開始時に保存する。対局中の所有権の変化とは分ける。
#[derive(Resource, Clone)]
pub(crate) struct InitialHoldSites {
    sites: HashMap<PlayerId, Vec<GridPosition>>,
    lines: HashMap<PlayerId, OnceLock<Option<TerrainLine>>>,
}

impl InitialHoldSites {
    pub(crate) fn observe(world: &World) -> Self {
        let mut sites: HashMap<_, Vec<_>> = HashMap::default();
        for entity in world.iter_entities() {
            if let (Some(pos), Some(property)) =
                (entity.get::<GridPosition>(), entity.get::<Property>())
                && matches!(property.terrain, Terrain::Capital | Terrain::Factory)
                && let Some(owner) = property.owner_id
            {
                sites.entry(owner).or_default().push(*pos);
            }
        }
        let lines = sites
            .keys()
            .map(|&owner| (owner, OnceLock::new()))
            .collect();
        Self { sites, lines }
    }

    pub(crate) fn line(&self, board: &TacticalBoard) -> Option<&TerrainLine> {
        self.line_for(board.player_id, &board.map, &board.registry)
    }

    pub(crate) fn line_for(
        &self,
        player_id: PlayerId,
        map: &Map,
        registry: &MasterDataRegistry,
    ) -> Option<&TerrainLine> {
        self.lines
            .get(&player_id)?
            .get_or_init(|| {
                let ours = self.sites.get(&player_id)?;
                let theirs = self
                    .sites
                    .iter()
                    .filter(|(id, _)| **id != player_id)
                    .flat_map(|(_, positions)| positions.iter().copied())
                    .collect::<Vec<_>>();
                select_terrain_line(map, registry, ours, &theirs)
            })
            .as_ref()
    }
}
