//! Stress invariants for undo/redo under rapid mixed operations (#36):
//! object ids stay unique, undo-all returns to the initial document,
//! redo-all returns to the final document, and rapid undo/redo
//! alternation toggles between exactly two states without drifting.

use qs_doc::{BorderEffect, Document, Effects, PointF};
use qs_edit::{Editor, Tool};
use std::collections::HashSet;

fn pt(x: f32, y: f32) -> PointF {
    PointF::new(x, y)
}

fn drag(e: &mut Editor, a: PointF, b: PointF) {
    e.pointer_down(a);
    e.pointer_move(b, false);
    e.pointer_up(b);
}

fn assert_ids_unique(e: &Editor) {
    let mut seen = HashSet::new();
    for o in e.doc().objects.iter() {
        assert!(seen.insert(o.id), "duplicate object id {:?}", o.id);
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // LCG: deterministic on every platform, no external crates.
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 11
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[test]
fn random_op_stream_undoes_to_origin_and_redoes_to_final() {
    let mut e = Editor::new(Document::new(400, 300, 1.0));
    let initial = e.doc().clone();
    let mut rng = Rng(0x5eed);
    // Under the 200-entry history cap: each iteration adds at most one
    // undoable step, so undo-all below can genuinely reach the origin.
    for _ in 0..120 {
        match rng.below(6) {
            0 => {
                e.set_tool(Tool::Rect);
                let x = rng.below(350) as f32;
                let y = rng.below(250) as f32;
                drag(&mut e, pt(x, y), pt(x + 20.0, y + 15.0));
            }
            1 => {
                e.set_tool(Tool::Pen);
                let x = rng.below(350) as f32;
                let y = rng.below(250) as f32;
                drag(&mut e, pt(x, y), pt(x + 30.0, y + 10.0));
            }
            2 => {
                let _ = e.undo();
            }
            3 => {
                let _ = e.redo();
            }
            4 => {
                let effects = Effects {
                    border: Some(BorderEffect {
                        width: 1.0 + rng.below(8) as f32,
                        ..Default::default()
                    }),
                    ..Default::default()
                };
                e.preview_effects(effects);
                e.finish_effects();
            }
            _ => {
                e.set_tool(Tool::Select);
                let x = rng.below(380) as f32;
                let y = rng.below(280) as f32;
                drag(&mut e, pt(x, y), pt(x, y));
            }
        }
        assert_ids_unique(&e);
    }
    e.finish_effects();
    let final_doc = e.doc().clone();

    while e.undo() {}
    assert!(!e.can_undo());
    // `next_id` is deliberately not part of the snapshot: restored
    // documents keep the monotonic counter so ids are never reused.
    let mut origin = initial;
    origin.next_id = e.doc().next_id;
    assert_eq!(e.doc(), &origin, "undo-all must return to the origin");

    while e.redo() {}
    assert!(!e.can_redo());
    assert_eq!(e.doc(), &final_doc, "redo-all must return to the final state");
    assert_ids_unique(&e);
}

#[test]
fn rapid_undo_redo_alternation_does_not_drift() {
    let mut e = Editor::new(Document::new(400, 300, 1.0));
    e.set_tool(Tool::Rect);
    drag(&mut e, pt(10.0, 10.0), pt(60.0, 40.0));
    let with_rect = e.doc().clone();
    for _ in 0..500 {
        assert!(e.undo());
        assert!(e.doc().objects.is_empty());
        assert!(e.redo());
        assert_eq!(e.doc(), &with_rect);
    }
    assert_ids_unique(&e);
}

#[test]
fn undo_stack_is_capped() {
    let mut e = Editor::new(Document::new(400, 300, 1.0));
    e.set_tool(Tool::Rect);
    for i in 0..250 {
        let x = 10.0 + (i % 20) as f32 * 10.0;
        drag(&mut e, pt(x, 10.0), pt(x + 5.0, 30.0));
    }
    assert_eq!(e.doc().objects.len(), 250);
    let mut undos = 0;
    while e.undo() {
        undos += 1;
    }
    assert_eq!(undos, 200, "history is capped at MAX_UNDO entries");
    assert_eq!(e.doc().objects.len(), 50);
}
