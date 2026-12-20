//! Shared AccessKit helpers for the small owner-drawn popup windows
//! (recording bar, quick-access card, toast, pins). The settings window
//! is large enough to carry its own tree builder in `settings::a11y`;
//! these surfaces only need a flat list of labeled controls.

use accesskit::{Action, Node, NodeId, Rect, Role, TreeId, TreeInfo, TreeUpdate};
use winit::window::Window;

pub const ROOT_ID: NodeId = NodeId(1);

/// One semantic control in a popup tree. Ids only need to be unique
/// within their own window — each surface numbers from 2 upward.
pub struct Control {
    pub id: NodeId,
    pub role: Role,
    pub label: String,
    /// logical rect (x, y, w, h) in the window's coordinate space
    pub rect: (f64, f64, f64, f64),
    pub desc: Option<String>,
}

impl Control {
    pub fn button(id: u64, label: impl Into<String>, rect: (f64, f64, f64, f64)) -> Self {
        Self {
            id: NodeId(id),
            role: Role::Button,
            label: label.into(),
            rect,
            desc: None,
        }
    }

    /// Non-interactive status text — VoiceOver can still land on it.
    pub fn text(id: u64, label: impl Into<String>, rect: (f64, f64, f64, f64)) -> Self {
        Self {
            id: NodeId(id),
            role: Role::Label,
            label: label.into(),
            rect,
            desc: None,
        }
    }

    pub fn described(mut self, desc: impl Into<String>) -> Self {
        self.desc = Some(desc.into());
        self
    }
}

/// Build a flat tree: window root + one node per control. Rebuilt after
/// every draw — the popups repaint often anyway, and AccessKit drops
/// unchanged nodes before they reach the platform.
pub fn popup_tree(win: &Window, title: &str, controls: &[Control]) -> TreeUpdate {
    let scale = win.scale_factor();
    let size = win.inner_size();
    let mut root = Node::new(Role::Window);
    root.set_label(title);
    root.set_bounds(Rect {
        x0: 0.0,
        y0: 0.0,
        x1: size.width as f64,
        y1: size.height as f64,
    });
    root.set_children(controls.iter().map(|c| c.id).collect::<Vec<_>>());

    let mut nodes = Vec::with_capacity(controls.len() + 1);
    nodes.push((ROOT_ID, root));
    for c in controls {
        let mut node = Node::new(c.role);
        node.set_label(c.label.clone());
        if let Some(d) = &c.desc {
            node.set_description(d.clone());
        }
        node.set_bounds(Rect {
            x0: c.rect.0 * scale,
            y0: c.rect.1 * scale,
            x1: (c.rect.0 + c.rect.2) * scale,
            y1: (c.rect.1 + c.rect.3) * scale,
        });
        if c.role != Role::Label {
            node.add_action(Action::Click);
            node.add_action(Action::Focus);
        }
        nodes.push((c.id, node));
    }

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

/// The three standard adapter events, condensed: surfaces only care
/// about "became active", "became inactive" and "click/focus on node X".
pub enum A11yInput {
    Activated,
    Deactivated,
    Click(NodeId),
    Focus,
    /// Actions a surface doesn't model — expand, scroll, selection…
    Ignore,
}

pub fn classify(ev: accesskit_winit::WindowEvent) -> A11yInput {
    match ev {
        accesskit_winit::WindowEvent::InitialTreeRequested => A11yInput::Activated,
        accesskit_winit::WindowEvent::AccessibilityDeactivated => A11yInput::Deactivated,
        accesskit_winit::WindowEvent::ActionRequested(req) => match req.action {
            Action::Click => A11yInput::Click(req.target_node),
            Action::Focus => A11yInput::Focus,
            _ => A11yInput::Ignore,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_ids_fit_in_tree() {
        // pure construction smoke test — popup_tree needs a window, so
        // node-building logic is exercised through Control here
        let c = Control::button(7, "Stop", (0.0, 0.0, 52.0, 26.0)).described("End the recording");
        assert_eq!(c.id, NodeId(7));
        assert_eq!(c.role, Role::Button);
        assert!(c.desc.is_some());
        let t = Control::text(8, "REC 0:07", (0.0, 0.0, 60.0, 20.0));
        assert_eq!(t.role, Role::Label);
    }
}
