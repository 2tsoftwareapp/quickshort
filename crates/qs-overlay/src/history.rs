//! Annotation drafting, text editing and undo/redo on the session.

use super::*;

impl Session {
    /// Begin a stroke with the armed tool at the cursor.
    pub(super) fn begin_annot(&mut self, t: Tool, p: Point) {
        // annotations live inside the captured region only
        let p = self.sel_clamp(p);
        self.draft = match t {
            // the text draft is edited in place (caret/IME), not dragged
            Tool::Text | Tool::Select => None,
            _ => t.gesture().map(|g| qs_doc::draft::Draft::begin(g, pf(p))),
        };
        self.caret = 0;
        self.caret_anchor = None;
        self.ime_seen = false;
        let rgb = annotate::PALETTE[self.color];
        let w = annotate::SIZES[self.size as usize] as f64;
        let next_step = 1 + self
            .annots
            .iter()
            .filter(|a| matches!(a, Annotation::Step { .. }))
            .count() as u32;
        self.active = Some(match t {
            Tool::Step => Annotation::Step {
                c: p,
                n: next_step,
                rgb,
            },
            Tool::Select => return, // armed select grabs, never strokes
            Tool::Pen => Annotation::Pen {
                pts: vec![p],
                w,
                rgb,
            },
            Tool::Highlighter => Annotation::Marker {
                pts: vec![p],
                w: annotate::MARKER_SIZES[self.size as usize] as f64,
                rgb,
            },
            Tool::Arrow => Annotation::Arrow { a: p, b: p, w, rgb },
            Tool::Rect => Annotation::Rect {
                r: Rect::new(p.x, p.y, 0, 0),
                w,
                rgb,
            },
            Tool::Ellipse => Annotation::Ellipse {
                r: Rect::new(p.x, p.y, 0, 0),
                w,
                rgb,
            },
            Tool::Blur => Annotation::Pixelate(Rect::new(p.x, p.y, 0, 0)),
            Tool::Text => Annotation::Text {
                pos: p,
                text: String::new(),
                px: annotate::TEXT_SIZES[self.font_size] as f64,
                bold: self.bold,
                rgb,
            },
            _ => unreachable!("overlay only arms the shared tool subset"),
        });
        self.dirty = true;
    }

    /// Commit the in-progress stroke into the annotation layer / bright canvas.
    pub(super) fn commit_annot(&mut self) {
        self.preedit.clear();
        self.caret_anchor = None;
        self.ime_seen = false;
        let draft = self.draft.take();
        let Some(an) = self.active.take() else { return };
        let ok = match &an {
            Annotation::Text { text, .. } => !text.trim().is_empty(),
            _ => draft.is_none_or(|d| {
                // arrows keep any nonzero length; boxes need a real area
                let min = if matches!(an, Annotation::Arrow { .. }) {
                    1.0
                } else {
                    MIN_SELECT as f32
                };
                !d.degenerate(min)
            }),
        };
        if !ok {
            return;
        }
        let op = if let Annotation::Pixelate(r) = an {
            let rc = self.canvas_rect(r);
            let (cw, ch) = self.canvas_dims();
            let block = self
                .canvas_monitor()
                .len(annotate::PIX_BLOCK as f64)
                .round()
                .max(2.0) as i32;
            let backup = annotate::pixelate_canvas(&mut self.bright, cw, ch, rc, block);
            Op::Add {
                pix: Some((rc, backup)),
            }
        } else {
            self.blit_to_layers(&an);
            Op::Add { pix: None }
        };
        self.annots.push(an);
        self.ops.push(op);
        self.redo.clear(); // a fresh edit invalidates the redo stack
        self.sync_tb_flags();
        self.dirty = true;
    }

    /// Rasterize a committed stroke into every window's physical-res layer —
    /// the same code path as the drag preview, so what you see while drawing
    /// is exactly what gets committed.
    fn blit_to_layers(&mut self, an: &Annotation) {
        for w in &mut self.wins {
            let s = w.win.inner_size();
            let layer = w
                .layer
                .get_or_insert_with(|| vec![0u32; s.width as usize * s.height as usize]);
            an.render_phys(
                &mut annotate::ArgbLayer {
                    buf: layer,
                    w: s.width as usize,
                    h: s.height as usize,
                },
                w.vrect,
                w.win.scale_factor(),
            );
        }
    }

    /// Rebuild the layer in every window from the annotation list — needed
    /// when Undo removes an overlapping stroke.
    pub(super) fn rerender_layers(&mut self) {
        for w in &mut self.wins {
            if let Some(l) = &mut w.layer {
                l.fill(0);
            }
        }
        let annots = std::mem::take(&mut self.annots);
        for a in &annots {
            // pixelate lives in `bright`, not the stroke layer — rendering it
            // here would bake its preview border into the committed layer
            if a.movable() {
                self.blit_to_layers(a);
            }
        }
        self.annots = annots;
    }

    /// `annots` changed: layers and toolbar catch up, selection invalidates.
    pub(super) fn after_edit(&mut self) {
        self.selected = None;
        self.rerender_layers();
        self.sync_tb_flags();
        self.dirty = true;
    }

    /// Index of the topmost annotation under `p` (last-to-first), if any.
    pub(super) fn hit_top(&self, p: Point) -> Option<usize> {
        self.annots.iter().rposition(|a| a.hit(p))
    }

    /// Point clamped into the confirmed selection — drawing, writing
    /// and moving are confined to the captured region.
    pub(super) fn sel_clamp(&self, p: Point) -> Point {
        match self.sel {
            Some(s) => Point::new(p.x.clamp(s.x, s.right()), p.y.clamp(s.y, s.bottom())),
            None => p,
        }
    }

    /// Ordered byte range of the draft-text selection, if non-empty.
    pub(super) fn edit_range(&self) -> Option<(usize, usize)> {
        let a = self.caret_anchor?;
        (a != self.caret).then_some((a.min(self.caret), a.max(self.caret)))
    }

    /// Insert `s` at the caret, replacing any selected text.
    pub(super) fn edit_insert(&mut self, s: &str) {
        let range = self.edit_range();
        if let Some(Annotation::Text { text, .. }) = &mut self.active {
            if let Some((a, b)) = range {
                text.drain(a..b);
                self.caret = a;
            }
            let c = floor_boundary(text, self.caret);
            text.insert_str(c, s);
            self.caret = c + s.len();
        }
        self.caret_anchor = None;
        self.dirty = true;
    }

    /// Backspace: delete the selection, else the char before the caret.
    pub(super) fn edit_backspace(&mut self) {
        let range = self.edit_range();
        if let Some(Annotation::Text { text, .. }) = &mut self.active {
            if let Some((a, b)) = range {
                text.drain(a..b);
                self.caret = a;
            } else {
                let c = floor_boundary(text, self.caret);
                let prev = prev_boundary(text, c);
                text.drain(prev..c);
                self.caret = prev;
            }
        }
        self.caret_anchor = None;
        self.dirty = true;
    }

    /// Forward-delete: same, for the char after the caret.
    pub(super) fn edit_delete(&mut self) {
        let range = self.edit_range();
        if let Some(Annotation::Text { text, .. }) = &mut self.active {
            if let Some((a, b)) = range {
                text.drain(a..b);
                self.caret = a;
            } else {
                let c = floor_boundary(text, self.caret);
                let next = next_boundary(text, c);
                text.drain(c..next);
            }
        }
        self.caret_anchor = None;
        self.dirty = true;
    }

    /// Arrow key: shift extends the selection, ⌘/Ctrl jumps to an end,
    /// plain arrows collapse the selection or step one char.
    pub(super) fn edit_move(&mut self, left: bool) {
        let Some(Annotation::Text { text, .. }) = &self.active else {
            return;
        };
        if self.mods.shift_key() {
            self.caret_anchor.get_or_insert(self.caret);
        } else if let Some((a, b)) = self.edit_range() {
            self.caret = if left { a } else { b };
            self.caret_anchor = None;
            self.dirty = true;
            return;
        } else {
            self.caret_anchor = None;
        }
        let c = floor_boundary(text, self.caret);
        self.caret = if self.mods.super_key() || self.mods.control_key() {
            if left {
                0
            } else {
                text.len()
            }
        } else if left {
            prev_boundary(text, c)
        } else {
            next_boundary(text, c)
        };
        self.dirty = true;
    }

    /// ⌘A: select the whole draft.
    pub(super) fn edit_select_all(&mut self) {
        if let Some(Annotation::Text { text, .. }) = &self.active {
            self.caret_anchor = Some(0);
            self.caret = text.len();
            self.dirty = true;
        }
    }

    pub(super) fn undo(&mut self) {
        // while an annot is detached in `grabbed`, op indexes into `annots`
        // would desync — no undo until the drag settles
        if self.grabbed.is_some() {
            return;
        }
        let Some(op) = self.ops.pop() else { return };
        match op {
            Op::Add { pix } => {
                let an = self.annots.pop().expect("Add op without annotation");
                if let Some((rc, back)) = pix {
                    let (cw, ch) = self.canvas_dims();
                    annotate::restore_canvas(&mut self.bright, cw, ch, rc, &back);
                }
                self.redo.push(RedoOp::Add(an));
            }
            Op::Move { idx, before, after } => {
                self.annots[idx] = before;
                self.redo.push(RedoOp::Move { idx, after });
            }
            Op::Remove { idx, annot } => {
                self.annots.insert(idx, annot);
                self.redo.push(RedoOp::Remove { idx });
            }
        }
        self.after_edit();
    }

    pub(super) fn redo(&mut self) {
        if self.grabbed.is_some() {
            return;
        }
        let Some(op) = self.redo.pop() else {
            return;
        };
        match op {
            RedoOp::Add(an) => {
                let pix = if let Annotation::Pixelate(r) = an {
                    // deterministic: re-pixelating the restored pixels
                    // reproduces both the edit and the backup it had
                    let rc = self.canvas_rect(r);
                    let (cw, ch) = self.canvas_dims();
                    let block = self
                        .canvas_monitor()
                        .len(annotate::PIX_BLOCK as f64)
                        .round()
                        .max(2.0) as i32;
                    let nb = annotate::pixelate_canvas(&mut self.bright, cw, ch, rc, block);
                    Some((rc, nb))
                } else {
                    None
                };
                self.annots.push(an);
                self.ops.push(Op::Add { pix });
            }
            RedoOp::Move { idx, after } => {
                let before = std::mem::replace(&mut self.annots[idx], after.clone());
                self.ops.push(Op::Move { idx, before, after });
            }
            RedoOp::Remove { idx } => {
                let annot = self.annots.remove(idx);
                self.ops.push(Op::Remove { idx, annot });
            }
        }
        self.after_edit();
    }

    /// Reset annotation state when the user starts a fresh selection.
    pub(super) fn clear_annots(&mut self) {
        self.annots.clear();
        self.redo.clear();
        self.active = None;
        self.draft = None;
        self.tool = None;
        self.selected = None;
        self.grabbed = None;
        for w in &mut self.wins {
            w.layer = None;
        }
        // newest-first: overlapping pixelate backups must peel back in LIFO
        // order or the newer backup re-stamps scrambled pixels over the
        // older one's originals
        let (cw, ch) = self.canvas_dims();
        for op in self.ops.drain(..).rev() {
            if let Op::Add {
                pix: Some((rc, back)),
            } = op
            {
                annotate::restore_canvas(&mut self.bright, cw, ch, rc, &back);
            }
        }
        self.preedit.clear();
        self.ime_seen = false;
    }
}
