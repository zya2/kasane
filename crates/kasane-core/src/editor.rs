//! Editing operations + undo/redo.
//!
//! Undo is snapshot-based: the project JSON model is small (assets
//! are referenced, not embedded), so keeping whole-project snapshots
//! is simpler and safer than a command log for v0.1. Drags use
//! transactions so one drag = one undo step.

use crate::model::*;
use std::collections::HashSet;

const UNDO_LIMIT: usize = 100;

#[derive(Debug, Clone)]
pub struct Editor {
    pub project: Project,
    undo_stack: Vec<Project>,
    redo_stack: Vec<Project>,
    transaction: Option<Project>,
}

impl Editor {
    pub fn new(project: Project) -> Editor {
        Editor {
            project,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            transaction: None,
        }
    }

    /// Record the current state as an undo point before mutating.
    pub fn checkpoint(&mut self) {
        if self.transaction.is_some() {
            return;
        }
        self.undo_stack.push(self.project.clone());
        if self.undo_stack.len() > UNDO_LIMIT {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    /// Begin a drag: mutations until `end_transaction` form one
    /// undo step.
    pub fn begin_transaction(&mut self) {
        if self.transaction.is_none() {
            self.transaction = Some(self.project.clone());
        }
    }

    pub fn end_transaction(&mut self) {
        if let Some(before) = self.transaction.take() {
            if before != self.project {
                self.undo_stack.push(before);
                if self.undo_stack.len() > UNDO_LIMIT {
                    self.undo_stack.remove(0);
                }
                self.redo_stack.clear();
            }
        }
    }

    pub fn undo(&mut self) -> bool {
        if let Some(prev) = self.undo_stack.pop() {
            self.redo_stack
                .push(std::mem::replace(&mut self.project, prev));
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(next) = self.redo_stack.pop() {
            self.undo_stack
                .push(std::mem::replace(&mut self.project, next));
            true
        } else {
            false
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    // ---------- layer operations (caller checkpoints) ----------

    pub fn add_layer(&mut self, comp_id: Id, mut layer: Layer) -> Id {
        layer.id = self.project.alloc_id();
        let id = layer.id;
        if let Some(comp) = self.project.comp_mut(comp_id) {
            comp.layers.insert(0, layer);
        }
        id
    }

    pub fn delete_layer(&mut self, comp_id: Id, layer_id: Id) {
        if let Some(comp) = self.project.comp_mut(comp_id) {
            comp.layers.retain(|l| l.id != layer_id);
            for l in &mut comp.layers {
                if l.parent == Some(layer_id) {
                    l.parent = None;
                }
                if l.track_matte.as_ref().map(|m| m.layer) == Some(layer_id) {
                    l.track_matte = None;
                }
            }
        }
    }

    pub fn duplicate_layer(&mut self, comp_id: Id, layer_id: Id) -> Option<Id> {
        let comp = self.project.comp(comp_id)?;
        let idx = comp.layer_index(layer_id)?;
        let mut copy = comp.layers[idx].clone();
        copy.id = self.project.alloc_id();
        copy.name = format!("{} コピー", copy.name);
        // Fresh ids for masks/effects so PropPath stays unambiguous.
        for m in &mut copy.masks {
            m.id = self.project.alloc_id();
        }
        for e in &mut copy.effects {
            e.id = self.project.alloc_id();
        }
        // A self-referencing matte follows the copy.
        if let Some(m) = &mut copy.track_matte {
            if m.layer == layer_id {
                m.layer = copy.id;
            }
        }
        let id = copy.id;
        self.project.comp_mut(comp_id)?.layers.insert(idx, copy);
        Some(id)
    }

    /// Move layer one step toward the front (`dir = -1`) or back.
    pub fn move_layer(&mut self, comp_id: Id, layer_id: Id, dir: i32) -> bool {
        let Some(comp) = self.project.comp_mut(comp_id) else {
            return false;
        };
        let Some(idx) = comp.layer_index(layer_id) else {
            return false;
        };
        let target = idx as i32 + dir;
        if target < 0 || target as usize >= comp.layers.len() {
            return false;
        }
        comp.layers.swap(idx, target as usize);
        true
    }

    /// Set parent, rejecting self-parenting and cycles.
    pub fn set_parent(&mut self, comp_id: Id, layer_id: Id, parent: Option<Id>) -> bool {
        if parent == Some(layer_id) {
            return false;
        }
        let Some(comp) = self.project.comp(comp_id) else {
            return false;
        };
        if let Some(p) = parent {
            // Walk up from the candidate parent; reaching layer_id
            // would create a cycle.
            let mut seen: HashSet<Id> = HashSet::new();
            let mut cur = comp.layer(p);
            while let Some(l) = cur {
                if l.id == layer_id || !seen.insert(l.id) {
                    return false;
                }
                cur = l.parent.and_then(|pp| comp.layer(pp));
            }
        }
        if let Some(comp) = self.project.comp_mut(comp_id) {
            if let Some(l) = comp.layer_mut(layer_id) {
                l.parent = parent;
                return true;
            }
        }
        false
    }

    /// Precompose the given layers into a new composition and replace
    /// them with one Comp layer. Returns the new layer id.
    pub fn precompose(&mut self, comp_id: Id, layer_ids: &[Id], name: String) -> Option<Id> {
        let comp = self.project.comp(comp_id)?.clone();
        let selected: Vec<Layer> = comp
            .layers
            .iter()
            .filter(|l| layer_ids.contains(&l.id))
            .cloned()
            .collect();
        if selected.is_empty() {
            return None;
        }
        let new_comp_id = self.project.alloc_id();
        let mut inner = Composition::new(new_comp_id, name.clone());
        inner.width = comp.width;
        inner.height = comp.height;
        inner.fps = comp.fps;
        inner.duration_frames = comp.duration_frames;
        inner.background = [0.0, 0.0, 0.0, 0.0];
        inner.layers = selected;
        // Parents pointing outside the selection are dropped.
        let inner_ids: HashSet<Id> = inner.layers.iter().map(|l| l.id).collect();
        for l in &mut inner.layers {
            if let Some(p) = l.parent {
                if !inner_ids.contains(&p) {
                    l.parent = None;
                }
            }
            if let Some(m) = l.track_matte {
                if !inner_ids.contains(&m.layer) {
                    l.track_matte = None;
                }
            }
        }
        self.project.compositions.push(inner);

        let insert_at = comp
            .layers
            .iter()
            .position(|l| layer_ids.contains(&l.id))
            .unwrap_or(0);
        let layer_id = self.project.alloc_id();
        let mut layer = Layer::new(layer_id, name, LayerKind::Comp { comp: new_comp_id }, &comp);
        let outer = self.project.comp_mut(comp_id)?;
        outer.layers.retain(|l| !layer_ids.contains(&l.id));
        // Outer references to moved layers follow the precomp layer.
        for l in &mut outer.layers {
            if l.parent.map(|p| layer_ids.contains(&p)).unwrap_or(false) {
                l.parent = Some(layer_id);
            }
            if let Some(m) = &mut l.track_matte {
                if layer_ids.contains(&m.layer) {
                    m.layer = layer_id;
                }
            }
        }
        // Anchor at comp centre, position at comp centre: the inner
        // comp renders 1:1 (its own coordinates are comp pixels).
        layer.transform.anchor[0] = crate::anim::Property::new(comp.width as f64 / 2.0);
        layer.transform.anchor[1] = crate::anim::Property::new(comp.height as f64 / 2.0);
        let id = layer.id;
        let pos = insert_at.min(outer.layers.len());
        outer.layers.insert(pos, layer);
        Some(id)
    }
}
