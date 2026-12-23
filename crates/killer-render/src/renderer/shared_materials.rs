//! The materials of the map. A town has thousands of pieces and a few hundred materials, so pieces that look alike share one.

use super::{DrawContext, GpuMaterial, SharedView};
use crate::pipeline::Vertices;
use l2_catalog::{Material, StageSource};
use rustc_hash::{FxHashMap, FxHasher};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct MaterialId(u32);

impl MaterialId {
    pub fn index(self) -> u128 {
        self.0.into()
    }
}

/// Everything the look of a piece depends on.
pub(super) struct Look<'a> {
    pub material: &'a Material,
    pub context: &'a DrawContext,
    pub mask: Option<&'a str>,
    pub lightmap: Option<&'a SharedView>,
    pub vertices: Vertices,
}

impl Look<'_> {
    /// Leaves the zone out, whose number changes when another tile goes.
    fn hash(&self) -> u64 {
        let mut hasher = FxHasher::default();
        (self.context.kind as u32, self.vertices, self.mask, self.material.passes.len()).hash(&mut hasher);
        for stage in &self.material.stages {
            if let StageSource::Texture(texture) = &stage.source {
                texture.path.hash(&mut hasher);
            }
        }
        hasher.finish()
    }
}

struct Entry {
    material: GpuMaterial,
    mask: Option<String>,
    users: u32,
    hash: Option<u64>,
    /// The last frame that brought it up to date.
    refreshed: u64,
}

impl Entry {
    fn looks_like(&self, look: &Look) -> bool {
        self.mask.as_deref() == look.mask
            && self.material.context == *look.context
            && self.material.passes.iter().all(|pass| pass.key.vertices == look.vertices && look.lightmap.is_none_or(|lightmap| Arc::ptr_eq(&pass.views.lightmap, lightmap)))
            && self.material.material == *look.material
    }
}

#[derive(Default)]
pub(super) struct SharedMaterials {
    entries: Vec<Option<Entry>>,
    free: Vec<u32>,
    /// Those that others may use as well.
    known: FxHashMap<u64, Vec<MaterialId>>,
}

impl SharedMaterials {
    /// One that looks the same and is there already.
    pub fn share(&mut self, look: &Look) -> Option<MaterialId> {
        let id = *self.known.get(&look.hash())?.iter().find(|id| self.entries[id.0 as usize].as_ref().is_some_and(|entry| entry.looks_like(look)))?;
        self.entries[id.0 as usize].as_mut()?.users += 1;
        Some(id)
    }

    fn insert(&mut self, entry: Entry) -> MaterialId {
        if let Some(index) = self.free.pop() {
            self.entries[index as usize] = Some(entry);
            return MaterialId(index);
        }
        self.entries.push(Some(entry));
        MaterialId(self.entries.len() as u32 - 1)
    }

    /// For one piece alone, which may change it.
    pub fn add(&mut self, material: GpuMaterial) -> MaterialId {
        self.insert(Entry { material, mask: None, users: 1, hash: None, refreshed: 0 })
    }

    /// For every piece that asks for this look. `material` was made for it.
    pub fn add_shared(&mut self, material: GpuMaterial, mask: Option<&str>, hash: u64) -> MaterialId {
        let id = self.insert(Entry { material, mask: mask.map(str::to_owned), users: 1, hash: Some(hash), refreshed: 0 });
        self.known.entry(hash).or_default().push(id);
        id
    }

    pub fn hash(look: &Look) -> u64 {
        look.hash()
    }

    /// Gives the material back once its last user has let go of it.
    pub fn release(&mut self, id: MaterialId) -> Option<GpuMaterial> {
        let slot = self.entries.get_mut(id.0 as usize)?;
        let entry = slot.as_mut()?;
        entry.users -= 1;
        if entry.users > 0 {
            return None;
        }
        let entry = slot.take()?;
        self.free.push(id.0);
        if let Some(hash) = entry.hash
            && let Some(alike) = self.known.get_mut(&hash)
        {
            alike.retain(|other| *other != id);
            if alike.is_empty() {
                self.known.remove(&hash);
            }
        }
        Some(entry.material)
    }

    pub fn get(&self, id: MaterialId) -> &GpuMaterial {
        let Some(entry) = &self.entries[id.0 as usize] else { unreachable!("a piece without its material") };
        &entry.material
    }

    pub fn get_mut(&mut self, id: MaterialId) -> &mut GpuMaterial {
        let Some(entry) = &mut self.entries[id.0 as usize] else { unreachable!("a piece without its material") };
        &mut entry.material
    }

    /// The material, the first time it is asked for in a frame.
    pub fn refresh(&mut self, id: MaterialId, frame: u64) -> Option<&GpuMaterial> {
        let entry = self.entries[id.0 as usize].as_mut()?;
        (std::mem::replace(&mut entry.refreshed, frame) != frame).then_some(&entry.material)
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut GpuMaterial> {
        self.entries.iter_mut().flatten().map(|entry| &mut entry.material)
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.iter().flatten().count()
    }
}
