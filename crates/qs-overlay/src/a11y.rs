//! AccessKit tree for the capture overlay windows. The overlay is the
//! most spatial surface in the app — the drag selection itself can't be
//! meaningfully operated without vision — but everything after the drag
//! is ordinary controls: action buttons, tool toggles, stroke options.
//! Those are exposed here so keyboard- and reader-driven users can finish
//! a capture once a selection exists (keyboard nudging, size presets and
//! smart-snap all create selections without pixel hunting).

use accesskit::{Action, Node, NodeId, Rect, Role, Toggled, TreeId, TreeInfo, TreeUpdate};

use crate::toolbar::{Action as TbAction, Item, SegKind, SizeBar, Tool, Toolbar};

const ROOT_ID: NodeId = NodeId(1);
const STATUS_ID: NodeId = NodeId(2);

fn tool_idx(t: Tool) -> u64 {
    // position in the shared tool table — collision-free for every tool,
    // stable within a session, though the overlay only ever arms nine
    Tool::ALL.iter().position(|x| *x == t).unwrap_or(0) as u64
}

fn idx_tool(i: u64) -> Option<Tool> {
    Tool::ALL.get(i as usize).copied()
}

fn action_idx(a: TbAction) -> u64 {
    match a {
        TbAction::Save => 0,
        TbAction::Copy => 1,
        TbAction::Ocr => 2,
        TbAction::Share => 3,
        TbAction::Scroll => 4,
        TbAction::Record => 5,
        TbAction::Edit => 6,
    }
}

fn idx_action(i: u64) -> Option<TbAction> {
    Some(match i {
        0 => TbAction::Save,
        1 => TbAction::Copy,
        2 => TbAction::Ocr,
        3 => TbAction::Share,
        4 => TbAction::Scroll,
        5 => TbAction::Record,
        6 => TbAction::Edit,
        _ => return None,
    })
}

/// Stable node ids — keyed by item identity, not layout position, so a
/// relayout never renumbers a control VoiceOver is resting on.
pub fn item_node_id(item: Item) -> NodeId {
    let id = match item {
        Item::Tool(t) => 100 + tool_idx(t),
        Item::Act(a) => 200 + action_idx(a),
        Item::Undo => 300,
        Item::Redo => 301,
        Item::More => 302,
        Item::Size(s) => 310 + s as u64,
        Item::Color(c) => 330 + c as u64,
        Item::Bold => 350,
        Item::FontSize(s) => 360 + s as u64,
    };
    NodeId(id)
}

pub fn item_from_node_id(id: NodeId) -> Option<Item> {
    let n = id.0;
    Some(match n {
        100..=130 => Item::Tool(idx_tool(n - 100)?),
        200..=206 => Item::Act(idx_action(n - 200)?),
        300 => Item::Undo,
        301 => Item::Redo,
        302 => Item::More,
        310..=329 => Item::Size((n - 310) as u8),
        330..=349 => Item::Color((n - 330) as usize),
        350 => Item::Bold,
        360..=399 => Item::FontSize((n - 360) as u8),
        _ => return None,
    })
}

fn tool_label(t: Tool) -> String {
    format!("{} tool", t.label())
}

fn tool_key_hint(t: Tool) -> String {
    format!("Shortcut {}", t.key().to_uppercase())
}

fn action_label(a: TbAction) -> &'static str {
    match a {
        TbAction::Save => "Save capture",
        TbAction::Copy => "Done — copy and save capture",
        TbAction::Ocr => "Copy text from capture",
        TbAction::Share => "Share capture as a link",
        TbAction::Scroll => "Scrolling capture",
        TbAction::Record => "Record this region",
        TbAction::Edit => "Open in editor",
    }
}

fn action_key_hint(a: TbAction) -> &'static str {
    match a {
        TbAction::Save => "Command S",
        TbAction::Copy => "Return",
        TbAction::Ocr => "Command T",
        TbAction::Share => "Command K",
        TbAction::Scroll => "Command G",
        TbAction::Record => "Command R",
        TbAction::Edit => "Command E",
    }
}

/// Size-bar segments get position-independent ids by kind so a relayout
/// (e.g. the last-used size appearing) doesn't renumber what VoiceOver
/// rests on: Current = 400, Custom = 401, preset i = 410 + i.
pub fn seg_node_id(kind: &SegKind, preset_idx: usize) -> NodeId {
    match kind {
        SegKind::Current => NodeId(400),
        SegKind::Custom => NodeId(401),
        SegKind::Size(_, _) => NodeId(410 + preset_idx as u64),
    }
}

/// Resolve a size-bar click to the live segment kind — ids carry the
/// preset index, sizes live in the bar itself.
pub fn seg_lookup(id: NodeId, sb: &SizeBar) -> Option<SegKind> {
    let mut preset = 0usize;
    for (kind, _, _) in &sb.segs {
        if seg_node_id(kind, preset) == id {
            return Some(*kind);
        }
        if matches!(kind, SegKind::Size(_, _)) {
            preset += 1;
        }
    }
    None
}

/// One toolbar item as a tree node. `tb` supplies current state (armed
/// tool, undo availability, selected options); `r` is the item's rect in
/// physical window-local pixels already.
fn item_node(item: Item, tb: &Toolbar, r: Rect) -> Node {
    let (role, label, desc) = match item {
        Item::Tool(t) => (
            Role::Button,
            tool_label(t),
            format!("{} — draw on the selection", tool_key_hint(t)),
        ),
        Item::Act(a) => (
            Role::Button,
            action_label(a).to_string(),
            format!("Shortcut {} — finishes the capture", action_key_hint(a)),
        ),
        Item::Undo => (
            Role::Button,
            "Undo annotation".to_string(),
            "Shortcut Command Z".to_string(),
        ),
        Item::Redo => (
            Role::Button,
            "Redo annotation".to_string(),
            "Shortcut Command Shift Z".to_string(),
        ),
        Item::More => (
            Role::Button,
            if tb.more {
                "Close extra tools".to_string()
            } else {
                "More tools and capture actions".to_string()
            },
            "Shows pen, ellipse, highlighter and the scrolling, recording, OCR and share actions"
                .to_string(),
        ),
        Item::Size(s) => (
            Role::RadioButton,
            format!(
                "Stroke size {}",
                ["small", "medium", "large"][s.min(2) as usize]
            ),
            "Stroke thickness for the next annotation".to_string(),
        ),
        Item::Color(c) => (
            Role::RadioButton,
            format!(
                "{} color",
                ["Red", "Orange", "Yellow", "Green", "Blue", "Purple", "White", "Black"]
                    .get(c)
                    .copied()
                    .unwrap_or("Palette")
            ),
            "Stroke color for the next annotation".to_string(),
        ),
        Item::Bold => (
            Role::CheckBox,
            "Bold text".to_string(),
            "Text weight for the text tool".to_string(),
        ),
        Item::FontSize(s) => (
            Role::RadioButton,
            format!("Font size {}", crate::annotate::TEXT_SIZES[s as usize]),
            "Text size for the text tool".to_string(),
        ),
    };
    let mut node = Node::new(role);
    node.set_label(label);
    node.set_description(desc);
    node.set_bounds(r);
    node.add_action(Action::Click);
    node.add_action(Action::Focus);
    match item {
        Item::Tool(t) => {
            node.set_toggled(Toggled::from(tb.tool == Some(t)));
        }
        Item::Undo if !tb.can_undo => {
            node.set_disabled();
        }
        Item::Redo if !tb.has_redo => {
            node.set_disabled();
        }
        Item::More => {
            node.set_expanded(tb.more);
        }
        Item::Size(s) => {
            node.set_selected(tb.size == s);
        }
        Item::Color(c) => {
            node.set_selected(tb.color == c);
        }
        Item::Bold => {
            node.set_toggled(Toggled::from(tb.bold));
        }
        Item::FontSize(s) => {
            node.set_selected(tb.font_size == s);
        }
        _ => {}
    }
    node
}

/// Build one window's tree. `vrect` = this monitor's rect in virtual
/// logical coords; `scale` = window scale factor; `(ww, wh)` = physical
/// window size. Buttons land in the window whose monitor holds the
/// selection — the others only carry the status text.
/// Window geometry the tree is built against — the monitor's virtual
/// rect, its scale factor and the physical window size.
pub struct WinGeo {
    pub vrect: qs_core::Rect,
    pub scale: f64,
    pub ww: u32,
    pub wh: u32,
}

pub fn overlay_tree(
    tb: Option<&Toolbar>,
    sel: Option<qs_core::Rect>,
    hint: &str,
    geo: &WinGeo,
    sb: Option<&SizeBar>,
) -> TreeUpdate {
    let (vrect, scale, ww, wh) = (geo.vrect, geo.scale, geo.ww, geo.wh);
    let mut nodes = Vec::new();
    let mut root = Node::new(Role::Window);
    root.set_label("Quickshort capture overlay");
    root.set_bounds(Rect {
        x0: 0.0,
        y0: 0.0,
        x1: ww as f64,
        y1: wh as f64,
    });

    let mut children = vec![STATUS_ID];
    let status = match sel {
        Some(s) => format!(
            "Selection {} by {} pixels — the capture toolbar is on this monitor. Escape cancels the capture.",
            s.w, s.h
        ),
        None => hint.to_string(),
    };
    let mut st = Node::new(Role::Label);
    st.set_label(status);
    st.set_bounds(Rect {
        x0: 0.0,
        y0: 0.0,
        x1: ww as f64,
        y1: (wh as f64) * 0.5,
    });
    nodes.push((STATUS_ID, st));

    // toolbar buttons intersecting this window, virtual-logical →
    // window-local physical
    let mut btn_nodes = Vec::new();
    if let Some(tb) = tb {
        for (item, r) in &tb.buttons {
            // toolbar geometry is virtual logical; only the monitor whose
            // vrect contains the button gets it
            // buttons mostly inside this monitor stay even if they leak
            // a pixel or two — dropping the control entirely is worse
            if r.x >= vrect.right() || r.y >= vrect.bottom() || r.right() <= vrect.x {
                continue;
            }
            let lx = (r.x - vrect.x) as f64 * scale;
            let ly = (r.y - vrect.y) as f64 * scale;
            let bounds = Rect {
                x0: lx,
                y0: ly,
                x1: lx + r.w as f64 * scale,
                y1: ly + r.h as f64 * scale,
            };
            btn_nodes.push((item_node_id(*item), item_node(*item, tb, bounds)));
            children.push(item_node_id(*item));
        }
    }
    // size-bar segments — same coordinate space as the toolbar
    if let Some(sb) = sb {
        let mut preset = 0usize;
        for (kind, r, text) in &sb.segs {
            if r.x >= vrect.right() || r.y >= vrect.bottom() || r.x < vrect.x || r.y < vrect.y {
                preset += matches!(kind, SegKind::Size(_, _)) as usize;
                continue;
            }
            let lx = (r.x - vrect.x) as f64 * scale;
            let ly = (r.y - vrect.y) as f64 * scale;
            let bounds = Rect {
                x0: lx,
                y0: ly,
                x1: lx + r.w as f64 * scale,
                y1: ly + r.h as f64 * scale,
            };
            let id = seg_node_id(kind, preset);
            let mut node = match kind {
                SegKind::Current => {
                    let mut n = Node::new(Role::Label);
                    n.set_label(format!("Selection size {text}"));
                    n
                }
                SegKind::Size(w, h) => {
                    let mut n = Node::new(Role::Button);
                    n.set_label(format!("Resize selection to {w} by {h}"));
                    n.set_description("Applies this exact size, keeping the selection center");
                    n.add_action(Action::Click);
                    n.add_action(Action::Focus);
                    n
                }
                SegKind::Custom => {
                    let mut n = Node::new(Role::Button);
                    n.set_label("Custom size".to_string());
                    n.set_description(
                        "Type an exact width and height, Enter applies, Escape cancels",
                    );
                    n.add_action(Action::Click);
                    n.add_action(Action::Focus);
                    n
                }
            };
            node.set_bounds(bounds);
            nodes.push((id, node));
            children.push(id);
            preset += matches!(kind, SegKind::Size(_, _)) as usize;
        }
    }
    nodes.extend(btn_nodes);

    root.set_children(children);
    nodes.insert(0, (ROOT_ID, root));
    TreeUpdate {
        nodes,
        tree: Some(TreeInfo {
            root: ROOT_ID,
            toolkit_name: Some("quickshort custom softbuffer UI".into()),
            toolkit_version: Some(env!("CARGO_PKG_VERSION").into()),
        }),
        tree_id: TreeId::ROOT,
        focus: ROOT_ID,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_ids_roundtrip() {
        let items = [
            Item::Tool(Tool::Select),
            Item::Tool(Tool::Step),
            Item::Act(TbAction::Copy),
            Item::Act(TbAction::Record),
            Item::Undo,
            Item::Redo,
            Item::More,
            Item::Size(2),
            Item::Color(7),
            Item::Bold,
            Item::FontSize(3),
        ];
        for item in items {
            let id = item_node_id(item);
            assert_eq!(item_from_node_id(id), Some(item), "id {} roundtrip", id.0);
        }
    }

    #[test]
    fn item_ids_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for t in [
            Tool::Select,
            Tool::Pen,
            Tool::Arrow,
            Tool::Rect,
            Tool::Ellipse,
            Tool::Highlighter,
            Tool::Text,
            Tool::Blur,
            Tool::Step,
        ] {
            assert!(seen.insert(item_node_id(Item::Tool(t))));
        }
        for a in [
            TbAction::Save,
            TbAction::Copy,
            TbAction::Ocr,
            TbAction::Share,
            TbAction::Scroll,
            TbAction::Record,
            TbAction::Edit,
        ] {
            assert!(seen.insert(item_node_id(Item::Act(a))));
        }
        for extra in [Item::Undo, Item::Redo, Item::More, Item::Bold] {
            assert!(seen.insert(item_node_id(extra)));
        }
        for s in 0..3u8 {
            assert!(seen.insert(item_node_id(Item::Size(s))));
        }
        for c in 0..8usize {
            assert!(seen.insert(item_node_id(Item::Color(c))));
        }
        for f in 0..crate::annotate::TEXT_SIZES.len() as u8 {
            assert!(seen.insert(item_node_id(Item::FontSize(f))));
        }
    }

    #[test]
    fn seg_lookup_roundtrips_live_bar() {
        let sb = SizeBar::layout(
            qs_core::Rect::new(100, 100, 400, 300),
            qs_core::Rect::new(0, 0, 1920, 1080),
            None,
            Some((800, 600)),
        );
        for (kind, _, _) in &sb.segs {
            let mut preset = 0usize;
            for (k2, _, _) in &sb.segs {
                if std::ptr::eq(k2, kind) {
                    break;
                }
                preset += matches!(k2, SegKind::Size(_, _)) as usize;
            }
            let id = seg_node_id(kind, preset);
            if matches!(kind, SegKind::Size(_, _) | SegKind::Custom) {
                assert_eq!(seg_lookup(id, &sb), Some(*kind));
            }
        }
    }
}
