//! Undo/redo history: whole-state snapshots capped at `MAX_UNDO` entries.
use qs_doc::{Object, Orientation, RectF};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::Editor;

const MAX_UNDO: usize = 200;

/// Source of revision ids, shared by every editor: an id names one state,
/// so a replaced editor can never repeat the one a host saved.
static NEXT_REV: AtomicU64 = AtomicU64::new(1);

fn fresh_rev() -> u64 {
    NEXT_REV.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone)]
pub(crate) struct Snap {
    /// revision of this content, restored with it
    rev: u64,
    objects: Vec<Object>,
    view: RectF,
    region: Option<RectF>,
    background: u32,
    step_start: u32,
    orientation: Orientation,
    effects: qs_doc::Effects,
    cutouts: Vec<qs_doc::Cutout>,
}

/// Content equality: the revision label is not content.
impl PartialEq for Snap {
    fn eq(&self, o: &Self) -> bool {
        // destructured so a new field cannot be left out of the comparison
        let Snap { rev: _, objects, view, region, background, step_start, orientation, effects, cutouts } = self;
        *objects == o.objects
            && *view == o.view
            && *region == o.region
            && *background == o.background
            && *step_start == o.step_start
            && *orientation == o.orientation
            && *effects == o.effects
            && *cutouts == o.cutouts
    }
}

impl Editor {
    /// Reports the current document as modified without touching its content,
    /// so an editor comparing revisions treats it as unsaved. Used when edits
    /// are recovered from a crashed session.
    pub fn mark_modified(&mut self) {
        self.bump_rev();
        // the change is outside the history, so no undo may claim to be back
        // at a state from before it
        for s in self.undo.iter_mut().chain(&mut self.redo) {
            s.rev = fresh_rev();
        }
    }

    /// The content changed in a way the history does (or will) cover.
    pub(crate) fn bump_rev(&mut self) {
        self.rev = fresh_rev();
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    // ---- snapshots / undo ----------------------------------------------

    pub(crate) fn snap(&self) -> Snap {
        Snap {
            rev: self.rev,
            objects: self.doc.objects.clone(),
            view: self.doc.view,
            region: self.doc.region,
            background: self.doc.background,
            step_start: self.doc.step_start,
            orientation: self.doc.orientation,
            effects: self.doc.effects.clone(),
            cutouts: self.doc.cutouts.clone(),
        }
    }

    fn restore(&mut self, s: Snap) {
        self.rev = s.rev;
        self.doc.objects = s.objects;
        self.doc.view = s.view;
        self.doc.region = s.region;
        self.doc.background = s.background;
        self.doc.step_start = s.step_start;
        self.doc.orientation = s.orientation;
        self.doc.effects = s.effects;
        self.doc.cutouts = s.cutouts;
        self.selection.retain(|id| self.doc.get(*id).is_some());
    }

    pub(crate) fn push_undo(&mut self, pre: Snap) {
        self.bump_rev();
        self.undo.push(pre);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub(crate) fn begin_change(&mut self) {
        self.finish_effects();
        if self.pre.is_none() {
            self.pre = Some(self.snap());
        }
    }

    pub(crate) fn end_change(&mut self) {
        if let Some(pre) = self.pre.take() {
            if pre != self.snap() {
                self.push_undo(pre);
            }
        }
    }

    /// Run `f` as one undo step (skipped when it changes nothing). Inside a
    /// text session the change folds into that session's step instead.
    pub(crate) fn record(&mut self, f: impl FnOnce(&mut Self)) {
        self.finish_effects();
        if self.edit.is_some() {
            let pre = self.snap();
            f(self);
            if pre != self.snap() {
                self.bump_rev();
            }
            return;
        }
        let mut pre = self.snap();
        // a live drag has moved content without relabelling it
        if self.is_dragging() {
            pre.rev = fresh_rev();
        }
        f(self);
        if pre != self.snap() {
            self.push_undo(pre);
        }
    }

    pub fn undo(&mut self) -> bool {
        self.finish_effects();
        self.end_text_edit();
        if self.is_dragging() {
            return false;
        }
        let Some(s) = self.undo.pop() else {
            return false;
        };
        let cur = self.snap();
        self.redo.push(cur);
        self.restore(s);
        true
    }

    pub fn redo(&mut self) -> bool {
        self.finish_effects();
        self.end_text_edit();
        if self.is_dragging() {
            return false;
        }
        let Some(s) = self.redo.pop() else {
            return false;
        };
        let cur = self.snap();
        self.undo.push(cur);
        self.restore(s);
        true
    }
}
