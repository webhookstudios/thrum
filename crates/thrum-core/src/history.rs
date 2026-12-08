//! Labeled undo/redo history stack. Audio buffers live inside `Arc<Vec<f32>>`, so snapshots are cheap.

use crate::model::{AssetStore, Project};

const MAX_HISTORY: usize = 80;

#[derive(Clone)]
pub struct Snapshot {
    pub label: String,
    pub project: Project,
    pub assets: AssetStore,
}

#[derive(Default)]
pub struct History {
    undo_stack: Vec<Snapshot>,
    redo_stack: Vec<Snapshot>,
}

impl History {
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    pub fn push(&mut self, label: impl Into<String>, project: &Project, assets: &AssetStore) {
        self.redo_stack.clear();
        self.undo_stack.push(Snapshot {
            label: label.into(),
            project: project.clone(),
            assets: assets.clone(),
        });
        if self.undo_stack.len() > MAX_HISTORY {
            self.undo_stack.remove(0);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo_stack.last().map(|s| s.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo_stack.last().map(|s| s.label.as_str())
    }

    pub fn undo(&mut self, current_project: &Project, current_assets: &AssetStore) -> Option<(String, Project, AssetStore)> {
        let prev = self.undo_stack.pop()?;
        let label = prev.label.clone();
        self.redo_stack.push(Snapshot {
            label: label.clone(),
            project: current_project.clone(),
            assets: current_assets.clone(),
        });
        Some((label, prev.project, prev.assets))
    }

    pub fn redo(&mut self, current_project: &Project, current_assets: &AssetStore) -> Option<(String, Project, AssetStore)> {
        let next = self.redo_stack.pop()?;
        let label = next.label.clone();
        self.undo_stack.push(Snapshot {
            label: label.clone(),
            project: current_project.clone(),
            assets: current_assets.clone(),
        });
        Some((label, next.project, next.assets))
    }
}
