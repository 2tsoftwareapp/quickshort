//! Pointer, keyboard and window events driving the session.

use super::*;

impl Session {
    /// Drag motion for the active gesture — grabbed annotations ride the
    /// pointer with incremental integer deltas (no drift, no per-frame
    /// clone of `before`); in-progress strokes feed the draft machine.
    /// Pure over session state: headless tests drive this directly.
    pub(super) fn drag_motion(&mut self) {
        if let Some(g) = &mut self.grabbed {
            // incremental integer delta — no drift, no per-frame
            // clone of `before`
            let dx = self.cursor.x - g.last.x;
            let dy = self.cursor.y - g.last.y;
            if dx != 0 || dy != 0 {
                g.annot.translate(dx, dy);
                // blocks stay inside the captured region
                if let Some(s) = self.sel {
                    let b = g.annot.bbox();
                    let fx = if b.x < s.x {
                        s.x - b.x
                    } else if b.right() > s.right() {
                        s.right() - b.right()
                    } else {
                        0
                    };
                    let fy = if b.y < s.y {
                        s.y - b.y
                    } else if b.bottom() > s.bottom() {
                        s.bottom() - b.bottom()
                    } else {
                        0
                    };
                    g.annot.translate(fx, fy);
                }
                g.last = self.cursor;
                self.dirty = true;
            }
        } else if self.anchor.is_some() || self.active.is_some() {
            let p = self.sel_clamp(self.cursor);
            if let Some(d) = &mut self.draft {
                d.update(pf(p), 0.0);
                let shape = d.shape();
                if let Some(an) = &mut self.active {
                    an.apply_draft(&shape);
                }
            }
            self.dirty = true;
        }
    }

    /// Pointer moved over window `i` (position in its physical px) — tracks the
    /// virtual cursor, feeds the pre-selection loupe, drags grabbed annotations
    /// and in-progress strokes, and hovers the toolbar/sizebar.
    fn on_cursor_moved(&mut self, i: usize, position: PhysicalPosition<f64>) {
        // position is physical px; virtual coords are logical
        let v = self.wins[i].vrect;
        let l = PhysicalPoint::new(position.x, position.y)
            .to_logical(&MonitorScale::new(self.wins[i].win.scale_factor()));
        self.cursor = Point::new(v.x + l.x, v.y + l.y);
        // before a selection the loupe follows the pointer: repaint
        // the monitor it is on, and the one it just left
        let prev = self.hover_px.map(|h| h.0);
        self.hover_px = Some((i, position.x, position.y));
        if self.sel.is_none() && self.anchor.is_none() {
            self.wins[i].win.request_redraw();
            if let Some(p) = prev.filter(|&p| p != i) {
                if let Some(w) = self.wins.get(p) {
                    w.win.request_redraw();
                }
            }
        }
        if self.grabbed.is_some() || self.anchor.is_some() || self.active.is_some() {
            self.drag_motion();
        } else if let Some(tb) = &mut self.toolbar {
            let h = tb.hit(self.cursor);
            if h != tb.hover {
                tb.hover = h;
                self.dirty = true;
            }
            let sh = self
                .sizebar
                .as_ref()
                .and_then(|sb| sb.seg_at(self.cursor))
                .filter(|_| self.size_input.is_none());
            if let Some(sb) = &mut self.sizebar {
                if sh != sb.hover {
                    sb.hover = sh;
                    self.dirty = true;
                }
            }
            let icon = self.cursor_icon();
            self.wins[i].win.set_cursor(icon);
        }
    }

    /// Mouse press/release over window `i` — the click state machine: selection
    /// drag, exact-size type-in, toolbar clicks, stroke start/commit, grab moves.
    pub(super) fn on_mouse_input(&mut self, i: usize, state: ElementState) {
        match state {
            ElementState::Pressed => {
                // the size bar sits above the toolbar in z-order
                let sb_seg = self.sizebar.as_ref().and_then(|sb| sb.hit(self.cursor));
                if let Some(seg) = sb_seg {
                    match seg {
                        toolbar::SegKind::Size(w, h) => self.apply_size(w, h),
                        toolbar::SegKind::Custom => {
                            self.size_input = Some((String::new(), String::new(), false));
                            self.relayout_sizebar();
                            self.dirty = true;
                        }
                        toolbar::SegKind::Current => {}
                    }
                    return;
                }
                // clicks while the type-in is live: on the bar do nothing,
                // anywhere else cancel it, then fall through normally
                if self.size_input.is_some() {
                    if self
                        .sizebar
                        .as_ref()
                        .is_some_and(|sb| sb.contains(self.cursor))
                    {
                        return;
                    }
                    self.size_input = None;
                    self.relayout_sizebar();
                    self.dirty = true;
                }
                if self
                    .sizebar
                    .as_ref()
                    .is_some_and(|sb| sb.contains(self.cursor))
                {
                    // padding inside the pill but off every segment
                    return;
                }
                // resolve the toolbar hit first so the borrows below are
                // free to mutate the whole App
                let hit_item = self
                    .toolbar
                    .as_ref()
                    .and_then(|tb| tb.hit(self.cursor).map(|bi| tb.buttons[bi].0));
                if let Some(item) = hit_item {
                    self.activate_item(item, i);
                    return;
                }
                if let Some(tb) = &self.toolbar {
                    if tb.contains(self.cursor) {
                        return; // padding area: swallow, don't start a drag
                    }
                    // armed tool: a click outside the toolbar starts a
                    // stroke — or moves the text caret when typing
                    if let Some(t) = self.tool {
                        if t == Tool::Select {
                            // grab the topmost picked annotation: it
                            // leaves `annots` and rides the preview path
                            if let Some(i) = self.hit_top(self.cursor) {
                                let an = self.annots.remove(i);
                                self.grabbed = Some(Grab {
                                    idx: i,
                                    before: an.clone(),
                                    annot: an,
                                    start: self.cursor,
                                    last: self.cursor,
                                });
                                self.selected = None;
                                self.rerender_layers();
                            } else {
                                self.selected = None;
                            }
                            self.dirty = true;
                            return;
                        }
                        // click inside the live draft moves the caret
                        // instead of ending the edit
                        if t == Tool::Text
                            && self.active.as_ref().is_some_and(|a| a.hit(self.cursor))
                        {
                            if let Some(i) = self
                                .active
                                .as_ref()
                                .and_then(|a| a.text_index_at(self.cursor))
                            {
                                self.caret = i;
                                self.caret_anchor = None;
                                self.dirty = true;
                            }
                            return;
                        }
                        self.commit_annot();
                        self.begin_annot(t, self.cursor);
                        return;
                    }
                    // No tool armed: clicking an existing annotation grabs
                    // and moves it instead of wiping the whole selection.
                    if let Some(hit_i) = self.hit_top(self.cursor) {
                        let an = self.annots.remove(hit_i);
                        self.grabbed = Some(Grab {
                            idx: hit_i,
                            before: an.clone(),
                            annot: an,
                            start: self.cursor,
                            last: self.cursor,
                        });
                        self.selected = None;
                        self.rerender_layers();
                        self.dirty = true;
                        return;
                    }
                    // clicked outside the toolbar and outside any annotation:
                    // start a fresh selection
                    self.toolbar = None;
                    self.sel = None;
                    self.clear_annots();
                    self.dirty = true;
                }
                // anchor-only change paints nothing yet; the first
                // motion event will redraw — skip the sync fullscreen
                // redraw here (it stalls the drag start)
                self.anchor = Some(self.cursor);
            }
            ElementState::Released => {
                if let Some(g) = self.grabbed.take() {
                    // a drag is a Move op; a bare click just selects
                    if self.cursor != g.start {
                        self.ops.push(Op::Move {
                            idx: g.idx,
                            before: g.before,
                            after: g.annot.clone(),
                        });
                        self.redo.clear();
                    }
                    self.annots.insert(g.idx, g.annot);
                    self.after_edit();
                    if self.cursor == g.start {
                        self.selected = Some(g.idx);
                    }
                    return;
                }
                if self.active.is_some() {
                    // text stays live for keyboard input until Enter /
                    // the next click — strokes commit on release
                    if !matches!(self.active, Some(Annotation::Text { .. })) {
                        self.commit_annot();
                    }
                    return;
                }
                let Some(a) = self.anchor.take() else { return };
                let sel = Rect::from_drag(a, self.cursor);
                if sel.w >= MIN_SELECT && sel.h >= MIN_SELECT {
                    self.enter_selection(sel);
                } else if let Some(snap) = self.smart_snap() {
                    // Smart Snap: a bare click on the frozen screen
                    // takes the rect bordered by its nearest edges —
                    // the accessibility-free way to hit a window's
                    // pixel-perfect bounds in one click (#84).
                    self.enter_selection(snap);
                } else {
                    self.finish(None);
                }
            }
        }
    }

    /// Key release — only the IME-swallowed-space payback cares about releases
    /// (winit#4526); everything else acts on presses.
    fn on_key_release(&mut self, event: &winit::event::KeyEvent) {
        let swallowed =
            matches!(event.logical_key, Key::Named(NamedKey::Space)) && !self.space_down;
        self.space_down = false;
        if swallowed
            && self.ime_seen
            && self.preedit.is_empty()
            && !self.mods.super_key()
            && !self.mods.control_key()
        {
            if let Some(Annotation::Text { text, .. }) = &mut self.active {
                // a commit that already carried the space isn't
                // owed a second one
                let c = floor_boundary(text, self.caret);
                if !text[..c].ends_with(' ') {
                    text.insert(c, ' ');
                    self.caret = c + 1;
                    self.dirty = true;
                }
            }
        }
    }

    /// Key press — the text editor owns the keyboard while a Text draft is live,
    /// then the exact-size type-in, then selection nudges and tool/action shortcuts.
    fn on_key_press(&mut self, i: usize, event: &winit::event::KeyEvent) {
        if matches!(event.logical_key, Key::Named(NamedKey::Space)) {
            self.space_down = true;
        }
        // text tool owns the keyboard while a Text annotation is
        // live: a real editing box — caret, selection, arrows,
        // ⌘A; Enter commits, Esc drops the draft
        if matches!(self.active, Some(Annotation::Text { .. })) {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => {
                    self.active = None;
                    self.draft = None;
                    self.preedit.clear();
                    self.ime_seen = false;
                }
                Key::Named(NamedKey::Enter) => self.commit_annot(),
                Key::Named(NamedKey::Backspace) => self.edit_backspace(),
                Key::Named(NamedKey::Delete) => self.edit_delete(),
                Key::Named(NamedKey::ArrowLeft) => self.edit_move(true),
                Key::Named(NamedKey::ArrowRight) => self.edit_move(false),
                Key::Named(NamedKey::Space) => self.edit_insert(" "),
                Key::Character(c)
                    if (self.mods.super_key() || self.mods.control_key()) && c.as_str() == "a" =>
                {
                    self.edit_select_all()
                }
                Key::Character(s) if !self.mods.super_key() && !self.mods.control_key() => {
                    self.edit_insert(s.as_str());
                }
                _ => {}
            }
            self.dirty = true;
            return;
        }
        // exact-size type-in owns the keyboard while live: digits
        // fill W then H, X/Tab hops fields, Enter applies, Esc drops
        if self.size_input.is_some() {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => {
                    self.size_input = None;
                }
                Key::Named(NamedKey::Enter) => {
                    // incomplete input stays open rather than
                    // vanishing — losing typed digits is worse
                    let parsed = self
                        .size_input
                        .as_ref()
                        .and_then(|(w, h, _)| toolbar::parse_size(w, h));
                    if let Some((w, h)) = parsed {
                        self.size_input = None;
                        self.apply_size(w, h);
                    }
                }
                Key::Named(NamedKey::Backspace) => {
                    if let Some((w, h, on_h)) = &mut self.size_input {
                        if *on_h {
                            if h.pop().is_none() {
                                *on_h = false;
                            }
                        } else {
                            w.pop();
                        }
                    }
                }
                Key::Named(NamedKey::Tab) => {
                    if let Some((w, _, on_h)) = &mut self.size_input {
                        if !w.is_empty() {
                            *on_h = true;
                        }
                    }
                }
                Key::Character(c) if !self.mods.super_key() && !self.mods.control_key() => {
                    if let Some((w, h, on_h)) = &mut self.size_input {
                        for ch in c.chars() {
                            if ch.is_ascii_digit() {
                                let f = if *on_h { &mut *h } else { &mut *w };
                                // 5 digits is past any real screen
                                if f.len() < 5 {
                                    f.push(ch);
                                }
                            } else if matches!(ch, 'x' | 'X' | '\u{d7}' | '*' | ' ')
                                && !w.is_empty()
                            {
                                *on_h = true;
                            }
                        }
                    }
                }
                _ => {}
            }
            self.relayout_sizebar();
            self.dirty = true;
            return;
        }
        // arrows nudge the selection 1px (Shift = 10px); Alt+arrows
        // resize it at the bottom-right edge instead of moving it
        if self.sel.is_some() && !self.mods.super_key() && !self.mods.control_key() {
            let step = if self.mods.shift_key() { 10 } else { 1 };
            let resize = self.mods.alt_key();
            let delta = match &event.logical_key {
                Key::Named(NamedKey::ArrowLeft) => Some((-step, 0)),
                Key::Named(NamedKey::ArrowRight) => Some((step, 0)),
                Key::Named(NamedKey::ArrowUp) => Some((0, -step)),
                Key::Named(NamedKey::ArrowDown) => Some((0, step)),
                _ => None,
            };
            if let Some((dx, dy)) = delta {
                self.nudge_sel(dx, dy, resize);
                return;
            }
        }
        // a digit starts the exact-size type-in (digits are free of
        // every tool and action binding)
        if !self.mods.super_key() && !self.mods.control_key() && !self.mods.alt_key() {
            if let Key::Character(c) = &event.logical_key {
                if c.chars().all(|ch| ch.is_ascii_digit()) && !c.is_empty() {
                    self.size_input = Some((c.to_string(), String::new(), false));
                    self.relayout_sizebar();
                    self.dirty = true;
                    return;
                }
            }
        }
        // Esc mid-grab: cancel the move, keep the annotation
        if matches!(event.logical_key, Key::Named(NamedKey::Escape)) && self.grabbed.is_some() {
            if let Some(g) = self.grabbed.take() {
                self.annots.insert(g.idx, g.before);
                self.after_edit();
            }
            return;
        }
        // Select tool: Esc deselects, Delete/Backspace removes it
        if let Some(i) = self.selected {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => {
                    self.selected = None;
                    self.dirty = true;
                    return;
                }
                Key::Named(NamedKey::Backspace) | Key::Named(NamedKey::Delete) => {
                    let annot = self.annots.remove(i);
                    self.ops.push(Op::Remove { idx: i, annot });
                    self.redo.clear();
                    self.after_edit();
                    return;
                }
                _ => {}
            }
        }
        if matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
            // a held key auto-repeats and would confirm its own discard
            if !event.repeat && self.confirm_discard() {
                self.finish(None);
            }
            return;
        }
        // Copy key before any selection: copy the colour under the
        // pointer. No tool or action key is live yet, so it can't
        // shadow one.
        if self.sel.is_none() && self.anchor.is_none() {
            if let Key::Character(c) = &event.logical_key {
                let ch = c.chars().next().map(|c| c.to_ascii_lowercase());
                let plain = !self.mods.super_key() && !self.mods.control_key();
                if ch == Some(self.prefs.keys.copy) && plain {
                    if let Some(rgb) = self.hover_pixel() {
                        self.picked = Some(hex(rgb));
                        self.done = true;
                    }
                    return;
                }
            }
        }
        // Enter = Done, the highlighted primary button (copy + save)
        if matches!(event.logical_key, Key::Named(NamedKey::Enter))
            && self.sel.is_some()
            && self.toolbar.is_some()
        {
            self.commit_annot();
            self.finish(Some(Action::Copy));
            return;
        }
        // Toolbar actions — same keys as the buttons. Ctrl/⌘+key is
        // the documented path; plain keys (S/C/…) work too so Linux
        // users aren't stuck when they skip the modifier.
        if self.sel.is_some() && self.toolbar.is_some() {
            if let Key::Character(c) = &event.logical_key {
                let Some(ch) = c.chars().next().map(|c| c.to_ascii_lowercase()) else {
                    return;
                };
                let modded = self.mods.super_key() || self.mods.control_key();
                if modded && ch == self.prefs.keys.undo {
                    if self.mods.shift_key() {
                        self.redo();
                    } else {
                        self.undo();
                    }
                    return;
                }
                // save/copy: plain S/C or Ctrl/⌘+key; rest need modifier
                let k = &self.prefs.keys;
                let act = if ch == k.save {
                    Some(Action::Save)
                } else if ch == k.copy {
                    Some(Action::Copy)
                } else if ch == k.edit {
                    Some(Action::Edit)
                } else if modded {
                    match ch {
                        x if x == k.ocr => Some(Action::Ocr),
                        x if x == k.share => Some(Action::Share),
                        x if x == k.scroll => Some(Action::Scroll),
                        x if x == k.record => Some(Action::Record),
                        _ => None,
                    }
                } else {
                    None
                };
                if let Some(a) = act {
                    log::info!("overlay action: {a:?} (key '{ch}')");
                    self.finish(Some(a));
                } else if let Some(t) = toolbar::tool_from_key(ch).filter(|_| !modded) {
                    self.commit_annot();
                    self.set_tool(Some(t), i);
                }
            }
        }
    }

    pub(super) fn window_event(&mut self, id: WindowId, event: WindowEvent) {
        if self.done {
            return;
        }
        let Some(i) = self.wins.iter().position(|w| w.win.id() == id) else {
            return;
        };
        // any other input means the user carried on: ask again next time.
        // Modifiers are excluded, they are half of the capture hotkey.
        let carried_on = match &event {
            WindowEvent::MouseInput { state, .. } => *state == ElementState::Pressed,
            WindowEvent::KeyboardInput { event, .. } => {
                event.state == ElementState::Pressed
                    && !matches!(
                        event.logical_key,
                        Key::Named(
                            NamedKey::Escape
                                | NamedKey::Shift
                                | NamedKey::Control
                                | NamedKey::Alt
                                | NamedKey::Super
                        )
                    )
            }
            _ => false,
        };
        if carried_on && self.discard_armed {
            self.discard_armed = false;
            self.dirty = true;
        }
        match event {
            WindowEvent::CloseRequested => self.finish(None),
            WindowEvent::RedrawRequested => self.draw(id),
            WindowEvent::CursorMoved { position, .. } => self.on_cursor_moved(i, position),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => self.on_mouse_input(i, state),
            // IME-composed text (Vietnamese Telex/VNI, dead keys) arrives as
            // Commit strings, not KeyboardInput; Preedit is the in-flight
            // composition — shown so the user can see what is being typed
            WindowEvent::Ime(winit::event::Ime::Preedit(s, _)) => {
                if matches!(self.active, Some(Annotation::Text { .. })) {
                    self.preedit = s;
                    self.ime_seen = true;
                    self.dirty = true;
                }
            }
            WindowEvent::Ime(winit::event::Ime::Commit(s)) => {
                self.preedit.clear();
                if matches!(self.active, Some(Annotation::Text { .. })) {
                    self.ime_seen = true;
                    self.edit_insert(&s);
                }
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            // a space the IME ate as its commit trigger leaks its release
            // without a press — pay it back, once (winit#4526)
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Released => {
                self.on_key_release(&event)
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.on_key_press(i, &event)
            }
            _ => {}
        }
    }
}
